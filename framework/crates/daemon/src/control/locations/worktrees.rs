//! Lists working locations and creates Git worktrees for agents. At startup, Facade Framework
//! checks the folder on the machine where the agent will run. It can create a worktree at the
//! checkout's current `HEAD`.
//!
//! The main checkout comes first, followed by the requested folder if it is distinct, then the
//! other worktrees sorted by branch name and path. A detached worktree uses its folder name in
//! place of a branch name. Paths are resolved through symbolic links and each location appears only
//! once. If the folder is outside a repository or Git is unavailable or fails to respond, the
//! folder itself is the only location.
//!
//! The daemon runs Git directly without a shell (LIFE-34). It removes environment variables that
//! could redirect Git to another repository or a prompt program, disables optional locks, requests
//! English output and allows up to 10 seconds for each read. Only one daemon serves each
//! environment, so an in-memory lock keeps it from creating two worktrees in the same `.worktrees`
//! folder at once.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use facade_base::files::{check_folder, folder_key, real_path};
use facade_base::model::error::{ErrorBody, Reason};
use facade_base::model::machine::{Kept, LocationKind, WorkingLocation, location_id};
use facade_base::process::without_error_dialog;
use facade_base::task::blocking_in_place;

/// The longest a question to Git may take.
const READ_LIMIT: Duration = Duration::from_secs(10);
/// The longest `git worktree add` may take.
const ADD_LIMIT: Duration = Duration::from_secs(120);
/// The longest a creation waits while another fills the same `.worktrees` folder.
const TURN_LIMIT: Duration = Duration::from_secs(120);

/// Variables that would point Git at another repository or a prompt program; Git never sees them.
const UNSET_FOR_GIT: [&str; 8] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_ASK_YESNO",
];

/// Lists the distinct working locations for `folder`. Returns an empty list if the path is not a
/// directory and just the folder if Git cannot list its checkouts.
pub(super) async fn places(folder: &str) -> Vec<WorkingLocation> {
    let opened = resolve(folder);
    if !Path::new(&opened).is_dir() {
        return Vec::new();
    }
    let Ok(checkouts) = Git::in_folder(Path::new(&opened)).checkouts().await else {
        return vec![plain_folder(&opened)];
    };
    let mut places: Vec<WorkingLocation> = Vec::new();
    for place in repository_places(&opened, checkouts) {
        if !places
            .iter()
            .any(|listed| same_folder(&listed.path, &place.path))
        {
            places.push(place);
        }
    }
    places
}

/// Lists the main checkout, if any, then `opened`, then the remaining worktrees sorted by label and
/// path. Skips a checkout if Git marks it as prunable and its folder is gone.
fn repository_places(opened: &str, listed: Vec<Checkout>) -> Vec<WorkingLocation> {
    let checkouts: Vec<Checkout> = listed
        .into_iter()
        .map(|checkout| Checkout {
            path: resolve(&checkout.path),
            ..checkout
        })
        .filter(|checkout| !checkout.prunable || Path::new(&checkout.path).exists())
        .collect();
    let mut places = Vec::new();
    let Some((first, rest)) = checkouts.split_first() else {
        places.push(plain_folder(opened));
        return places;
    };
    if !first.bare {
        places.push(first.place(LocationKind::MainCheckout));
    }
    let opened_place = match checkouts
        .iter()
        .position(|checkout| same_folder(&checkout.path, opened))
    {
        Some(index) if !checkouts[index].bare => checkouts[index].place(if index == 0 {
            LocationKind::MainCheckout
        } else {
            LocationKind::Worktree
        }),
        _ => plain_folder(opened),
    };
    places.push(opened_place);
    let mut others: Vec<&Checkout> = rest.iter().collect();
    others.sort_by_cached_key(|checkout| (checkout.label(), checkout.path.clone()));
    places.extend(
        others
            .into_iter()
            .map(|checkout| checkout.place(LocationKind::Worktree)),
    );
    places
}

/// A folder as a location of its own, named by its last part.
fn plain_folder(path: &str) -> WorkingLocation {
    place_at(path.to_owned(), last_part(path), LocationKind::Folder)
}

fn place_at(path: String, label: String, kind: LocationKind) -> WorkingLocation {
    WorkingLocation {
        location_id: location_id(&path),
        label,
        path,
        kind,
    }
}

/// Whether `a` and `b` name the same folder, as the system compares folders.
fn same_folder(a: &str, b: &str) -> bool {
    folder_key(Path::new(a)) == folder_key(Path::new(b))
}

/// `path` with its links resolved, or as it is where it does not exist.
fn resolve(path: &str) -> String {
    match real_path(Path::new(path)) {
        Ok(real) => real.to_string_lossy().into_owned(),
        Err(_) => path.to_owned(),
    }
}

fn last_part(path: &str) -> String {
    match Path::new(path).file_name() {
        Some(name) => name.to_string_lossy().into_owned(),
        None => path.to_owned(),
    }
}

/// One checkout of a repository, from `git worktree list --porcelain`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Checkout {
    path: String,
    /// The branch it has out, without `refs/heads/`; None when detached or bare.
    branch: Option<String>,
    bare: bool,
    /// Git reports its folder missing, so it may be pruned.
    prunable: bool,
}

impl Checkout {
    /// Its branch, or its folder's name where it has none.
    fn label(&self) -> String {
        self.branch.clone().unwrap_or_else(|| last_part(&self.path))
    }

    fn place(&self, kind: LocationKind) -> WorkingLocation {
        place_at(self.path.clone(), self.label(), kind)
    }
}

/// The checkouts `git worktree list --porcelain` printed: the main checkout or bare repository,
/// then the linked worktrees. Each `worktree` line opens a checkout; the lines after it describe it.
fn parse_checkouts(porcelain: &str) -> Vec<Checkout> {
    let mut checkouts: Vec<Checkout> = Vec::new();
    for line in porcelain.lines() {
        if let Some(path) = line.strip_prefix("worktree ") {
            checkouts.push(Checkout {
                path: path.to_owned(),
                branch: None,
                bare: false,
                prunable: false,
            });
            continue;
        }
        let Some(checkout) = checkouts.last_mut() else {
            continue;
        };
        if line == "bare" {
            checkout.bare = true;
        } else if line == "prunable" || line.starts_with("prunable ") {
            checkout.prunable = true;
        } else if let Some(reference) = line.strip_prefix("branch ") {
            let name = reference.strip_prefix("refs/heads/").unwrap_or(reference);
            checkout.branch = Some(name.to_owned());
        }
    }
    checkouts
}

/// How Git's refusal of a branch name ends.
const REFUSED_NAME: &str = "is not a valid branch name";

/// Why Git gave no answer.
#[derive(Debug)]
enum GitError {
    /// There is no `git` program.
    Missing,
    /// The folder belongs to no repository.
    NotARepository,
    /// Git said why, in these words.
    Failed(String),
    /// Git did not finish within this long.
    TimedOut(Duration),
}

impl std::fmt::Display for GitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing => f.write_str("Git is not installed"),
            Self::NotARepository => f.write_str("The folder is not in a Git repository"),
            Self::Failed(words) => f.write_str(words),
            Self::TimedOut(limit) => {
                write!(f, "Git did not answer within {} seconds", limit.as_secs())
            }
        }
    }
}

/// Git, asked about one folder.
#[derive(Clone, Copy)]
struct Git<'a> {
    folder: &'a Path,
}

impl<'a> Git<'a> {
    fn in_folder(folder: &'a Path) -> Self {
        Self { folder }
    }

    /// Runs `git -C <folder> <args>` for at most `limit` and returns what it printed.
    async fn run(self, args: &[&str], limit: Duration) -> Result<String, GitError> {
        let mut command = tokio::process::Command::from(facade_base::programs::command("git"));
        command
            .arg("-C")
            .arg(self.folder)
            .args(args)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("LC_ALL", "en_US.UTF-8")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        for name in UNSET_FOR_GIT {
            command.env_remove(name);
        }
        let started = without_error_dialog(|| command.spawn());
        let ended = async { started?.wait_with_output().await };
        let output = match tokio::time::timeout(limit, ended).await {
            Ok(Ok(output)) => output,
            Ok(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(GitError::Missing);
            }
            Ok(Err(error)) => {
                return Err(GitError::Failed(format!("Could not run Git: {error}")));
            }
            Err(_) => return Err(GitError::TimedOut(limit)),
        };
        if output.status.success() {
            return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
        }
        let said = String::from_utf8_lossy(&output.stderr);
        let said = said.trim();
        // Git quotes a refused branch name in full, and a line of the name can look like this error.
        if !said.ends_with(REFUSED_NAME)
            && said
                .lines()
                .any(|line| line.starts_with("fatal: not a git repository"))
        {
            Err(GitError::NotARepository)
        } else {
            Err(GitError::Failed(
                said.strip_prefix("fatal: ").unwrap_or(said).to_owned(),
            ))
        }
    }

    /// Whether a quick question to Git gets a yes.
    async fn agrees(self, args: &[&str]) -> bool {
        self.run(args, READ_LIMIT).await.is_ok()
    }

    async fn checkouts(self) -> Result<Vec<Checkout>, GitError> {
        let listed = self
            .run(&["worktree", "list", "--porcelain"], READ_LIMIT)
            .await?;
        Ok(parse_checkouts(&listed))
    }

    /// Whether the checkout has a commit for a new branch to start from.
    async fn has_commits(self) -> bool {
        self.agrees(&["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])
            .await
    }

    async fn has_branch(self, branch: &str) -> bool {
        let reference = format!("refs/heads/{branch}");
        self.agrees(&["show-ref", "--verify", "--quiet", &reference])
            .await
    }

    async fn require_new_branch(self, branch: &str) -> Result<(), ErrorBody> {
        if self.has_branch(branch).await {
            let why = format!("branch {branch:?} already exists. Use a new branch name.");
            return Err(not_created(Reason::InvalidArgument, &why));
        }
        Ok(())
    }
}

/// The turns that keep creations into one `.worktrees` folder one at a time.
#[derive(Default)]
pub(in crate::control) struct Creations {
    turns: Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>,
}

impl Creations {
    /// Waits, at most [`TURN_LIMIT`], until no other creation is filling `parent`.
    async fn wait_turn(
        &self,
        parent: &Path,
    ) -> Result<tokio::sync::OwnedMutexGuard<()>, ErrorBody> {
        let turn = Arc::clone(
            self.turns
                .lock()
                .unwrap()
                .entry(parent.to_path_buf())
                .or_default(),
        );
        tokio::time::timeout(TURN_LIMIT, turn.lock_owned())
            .await
            .map_err(|_| {
                worktree_failed(format!(
                    "Another worktree is being created in {}; the {}-second wait expired",
                    parent.display(),
                    TURN_LIMIT.as_secs()
                ))
            })
    }
}

fn worktree_failed(message: String) -> ErrorBody {
    ErrorBody::new(Reason::WorktreeFailed, message)
}

/// Refuses a worktree before anything has changed. `why` is the rest of the sentence.
fn not_created(reason: Reason, why: &str) -> ErrorBody {
    let message = format!("The worktree was not created because {why}");
    ErrorBody::new(reason, message)
}

/// Builds a worktree error that names `source` and explains why the Git query failed.
fn unanswered(reason: Reason, source: &Path, error: &GitError) -> ErrorBody {
    let shown = source.display();
    let message = format!("Could not create a worktree from {shown}: {error}");
    ErrorBody::new(reason, message)
}

/// Checks the selected folder on the running machine. Git is only needed for a new worktree.
pub(in crate::control) async fn preflight(
    source: &Path,
    branch: Option<&str>,
) -> Result<(), ErrorBody> {
    check_source_folder(source)?;
    if let Some(branch) = branch {
        let repository = Repository::read(source).await?;
        let destination = repository.destination(branch).await?;
        repository.check_available(branch, &destination).await?;
    }
    Ok(())
}

/// Creates a branch at the source checkout's current HEAD and uses its name as the worktree path.
pub(in crate::control) async fn create_worktree(
    source: &Path,
    branch: &str,
    creations: &Creations,
) -> Result<WorkingLocation, ErrorBody> {
    check_source_folder(source)?;
    let repository = Repository::read(source).await?;
    let destination = repository.destination(branch).await?;
    let _turn = creations.wait_turn(&repository.parent).await?;
    repository.check_available(branch, &destination).await?;
    add_worktree(repository.git, branch, &destination).await
}

fn check_source_folder(source: &Path) -> Result<(), ErrorBody> {
    blocking_in_place(|| check_folder(source)).map_err(ErrorBody::invalid_argument)
}

/// The source checkout and the paths Git already has registered in its repository.
struct Repository<'a> {
    git: Git<'a>,
    /// The `.worktrees` folder beside the main checkout.
    parent: PathBuf,
    registered: Vec<String>,
}

impl<'a> Repository<'a> {
    async fn read(source: &'a Path) -> Result<Self, ErrorBody> {
        let shown = source.display();
        let refused = |why: String| not_created(Reason::InvalidArgument, &why);
        let outside = || refused(format!("{shown} is not in a Git repository."));
        let git = Git::in_folder(source);
        let checkouts = match git.checkouts().await {
            Ok(checkouts) => checkouts,
            Err(GitError::NotARepository) => return Err(outside()),
            Err(error) => return Err(unanswered(Reason::WorktreeFailed, source, &error)),
        };
        let main = checkouts.first().ok_or_else(outside)?;
        if !git.has_commits().await {
            let why = format!("the current branch in {shown} has no commits yet.");
            return Err(refused(why));
        }
        Ok(Self {
            git,
            parent: PathBuf::from(format!("{}.worktrees", main.path.trim_end_matches('/'))),
            registered: checkouts
                .into_iter()
                .map(|checkout| checkout.path)
                .collect(),
        })
    }

    async fn destination(&self, branch: &str) -> Result<PathBuf, ErrorBody> {
        let checked = self
            .git
            .run(&["check-ref-format", "--branch", branch], READ_LIMIT)
            .await;
        // Git also accepts a spelling such as `@{-1}`, and prints the name it stands for.
        let valid = match checked {
            Ok(name) => name.lines().next() == Some(branch),
            Err(GitError::Failed(why)) if why.ends_with(REFUSED_NAME) => false,
            Err(error) => {
                let source = self.git.folder;
                return Err(unanswered(Reason::InvalidArgument, source, &error));
            }
        };
        if !valid {
            let why = format!("{branch:?} is not a valid Git branch name.");
            return Err(not_created(Reason::InvalidArgument, &why));
        }
        let destination = self.parent.join(branch);
        if !branch.split('/').all(facade_base::files::valid_folder_name) {
            return Err(worktree_failed(format!(
                "The worktree path {} contains a folder name this machine does not support",
                destination.display()
            )));
        }
        Ok(destination)
    }

    async fn check_available(&self, branch: &str, destination: &Path) -> Result<(), ErrorBody> {
        self.git.require_new_branch(branch).await?;
        let shown = destination.display();
        let taken = || worktree_failed(format!("The worktree path {shown} is already in use"));
        if registered_at(destination, &self.registered) {
            return Err(taken());
        }
        match tokio::fs::symlink_metadata(destination).await {
            Ok(_) => return Err(taken()),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => {
                return Err(worktree_failed(format!(
                    "Could not use the worktree path {shown}: {error}"
                )));
            }
        }
        // A slash in the branch adds parent folders. A missing parent can be created by Git.
        for parent in destination
            .ancestors()
            .skip(1)
            .take_while(|path| path.starts_with(&self.parent))
        {
            let shown = parent.display();
            match tokio::fs::metadata(parent).await {
                Ok(metadata) if metadata.is_dir() => break,
                Ok(_) => {
                    let why = format!("{shown} is not a folder.");
                    return Err(not_created(Reason::WorktreeFailed, &why));
                }
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(worktree_failed(format!(
                        "Could not use the worktree parent {shown}: {error}"
                    )));
                }
            }
        }
        Ok(())
    }
}

async fn add_worktree(
    git: Git<'_>,
    branch: &str,
    destination: &Path,
) -> Result<WorkingLocation, ErrorBody> {
    let path = destination.to_string_lossy();
    let added = git
        .run(&["worktree", "add", "-b", branch, &path, "HEAD"], ADD_LIMIT)
        .await;
    let Err(error) = added else {
        return Ok(place_at(
            resolve(&path),
            branch.to_owned(),
            LocationKind::Worktree,
        ));
    };
    let kept = Kept {
        branch: git.has_branch(branch).await.then(|| branch.to_owned()),
        path: destination
            .symlink_metadata()
            .is_ok()
            .then(|| path.to_string()),
    };
    Err(partial_failure(&path, &error, kept))
}

/// The error of a `git worktree add` that failed, naming the branch and folder it left behind.
fn partial_failure(destination: &str, error: &GitError, kept: Kept) -> ErrorBody {
    let left = match (&kept.branch, &kept.path) {
        (None, None) => String::new(),
        (Some(branch), None) => format!("; branch {branch} was created and kept"),
        (None, Some(path)) => format!("; folder {path} was created and kept"),
        (Some(branch), Some(path)) => {
            format!("; branch {branch} and folder {path} were created and kept")
        }
    };
    let mut failure = worktree_failed(format!(
        "Could not create worktree {destination}: {error}{left}"
    ));
    if kept.branch.is_some() || kept.path.is_some() {
        failure.data.kept = Some(kept);
    }
    failure
}

fn registered_at(path: &Path, registered: &[String]) -> bool {
    let key = folder_key(path);
    registered
        .iter()
        .any(|other| folder_key(Path::new(other)) == key)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A repository in `folder` with one commit on `main`, made without the person's own Git
    /// settings.
    fn repository(folder: &Path) {
        std::fs::create_dir_all(folder).unwrap();
        let run = |args: &[&str]| {
            let done = std::process::Command::new("git")
                .arg("-C")
                .arg(folder)
                .args(args)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("LC_ALL", "en_US.UTF-8")
                .output()
                .unwrap();
            assert!(
                done.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&done.stderr)
            );
        };
        run(&["init", "-q", "-b", "main"]);
        run(&[
            "-c",
            "user.name=Facade Framework",
            "-c",
            "user.email=facade@example.invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "first",
        ]);
    }

    /// Each entry of the porcelain list: its path, its branch where it has one, bare, detached and
    /// prunable ones.
    #[test]
    fn the_porcelain_worktree_list_reads_as_checkouts() {
        let listed = "worktree /r\nHEAD 1\nbranch refs/heads/main\n\nworktree /r.worktrees/x\nHEAD \
                      2\ndetached\n\n\
                      worktree /gone\nHEAD 3\nbranch refs/heads/feature/y\nprunable gitdir file \
                      points to non-existent location\n\n";
        assert_eq!(
            parse_checkouts(listed),
            [
                Checkout {
                    path: "/r".into(),
                    branch: Some("main".into()),
                    bare: false,
                    prunable: false
                },
                Checkout {
                    path: "/r.worktrees/x".into(),
                    branch: None,
                    bare: false,
                    prunable: false
                },
                Checkout {
                    path: "/gone".into(),
                    branch: Some("feature/y".into()),
                    bare: false,
                    prunable: true
                },
            ]
        );
        assert_eq!(
            parse_checkouts("worktree /b.git\nbare\n"),
            [Checkout {
                path: "/b.git".into(),
                branch: None,
                bare: true,
                prunable: false
            }]
        );
    }

    /// The main checkout comes first, followed by the requested folder if distinct, then the other
    /// worktrees. Each appears once. A folder outside a repository appears on its own.
    #[tokio::test]
    async fn a_folder_reads_as_its_repository_s_checkouts_and_a_plain_one_as_itself() {
        let root = facade_base::test_support::TestFolder::new("places");
        let repo = root.join("app");
        repository(&repo);
        std::fs::create_dir_all(repo.join("src")).unwrap();
        let creations = Creations::default();
        let branch = "feature/review";
        let destination = root.join("app.worktrees/feature/review");
        preflight(&repo, Some(branch)).await.unwrap();
        assert!(!root.join("app.worktrees").exists());
        let created = create_worktree(&repo, branch, &creations).await.unwrap();
        let plain = root.join("notes");
        std::fs::create_dir_all(&plain).unwrap();
        preflight(&plain, None).await.unwrap();

        let place = |path: &Path, label: &str, kind| {
            place_at(resolve(&path.to_string_lossy()), label.into(), kind)
        };
        let main = place(&repo, "main", LocationKind::MainCheckout);
        let worktree = place(&destination, branch, LocationKind::Worktree);
        assert_eq!(created, worktree);
        let folder = |path: &Path| path.to_string_lossy().into_owned();
        assert_eq!(
            places(&folder(&repo)).await,
            [main.clone(), worktree.clone()]
        );
        let inside = repo.join("src");
        assert_eq!(
            places(&folder(&inside)).await,
            [main, place(&inside, "src", LocationKind::Folder), worktree]
        );
        assert_eq!(
            places(&folder(&plain)).await,
            [place(&plain, "notes", LocationKind::Folder)]
        );
        assert_eq!(places(&folder(&root.join("gone"))).await, []);
    }

    /// A new worktree goes in `<main>.worktrees/<branch>`. If the branch or path is taken or Git
    /// rejects the branch name, the request fails before anything changes (LIFE-34).
    #[tokio::test]
    async fn a_worktree_is_made_beside_the_main_checkout_and_refused_before_any_change_where_git_would_not_take_it()
     {
        let root = facade_base::test_support::TestFolder::new("create");
        let repo = root.join("app");
        repository(&repo);
        let creations = Creations::default();
        let made = create_worktree(&repo, "review-api", &creations)
            .await
            .unwrap();
        let path = resolve(&root.join("app.worktrees/review-api").to_string_lossy());
        assert_eq!(
            made,
            WorkingLocation {
                location_id: location_id(&path),
                label: "review-api".into(),
                path,
                kind: LocationKind::Worktree,
            }
        );
        let again = create_worktree(&repo, "review-api", &creations)
            .await
            .unwrap_err();
        assert_eq!(
            (again.data.reason, again.message.as_str()),
            (
                Reason::InvalidArgument,
                "The worktree was not created because branch \"review-api\" already exists. Use a new \
                 branch name."
            )
        );
        std::fs::create_dir(root.join("app.worktrees/taken")).unwrap();
        let taken = preflight(&repo, Some("taken")).await.unwrap_err();
        assert_eq!(taken.data.reason, Reason::WorktreeFailed);
        assert!(taken.message.ends_with("taken is already in use"));
        let refused = create_worktree(&repo, "taken", &creations)
            .await
            .unwrap_err();
        assert_eq!(refused.message, taken.message);
        // Git quotes the name in its error. No name must look like Git's error about a repository.
        for name in [
            "bad..name",
            "not a git repository",
            "x\nfatal: not a git repository",
        ] {
            let refused = create_worktree(&repo, name, &creations).await.unwrap_err();
            assert_eq!(
                (refused.data.reason, refused.data.kept),
                (Reason::InvalidArgument, None)
            );
            assert_eq!(
                refused.message,
                format!(
                    "The worktree was not created because {name:?} is not a valid Git branch name."
                )
            );
        }
        // If Git cannot check the branch name, report the failure without calling the name invalid.
        let gone = root.join("gone");
        let repository = Repository {
            git: Git::in_folder(&gone),
            parent: root.join("gone.worktrees"),
            registered: Vec::new(),
        };
        let unchecked = repository.destination("x").await.unwrap_err();
        assert_eq!(unchecked.data.reason, Reason::InvalidArgument);
        let expected = format!("Could not create a worktree from {}: ", gone.display());
        assert!(
            unchecked.message.starts_with(&expected),
            "{}",
            unchecked.message
        );
        let plain = root.join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        let outside = create_worktree(&plain, "x", &creations).await.unwrap_err();
        assert!(
            outside
                .message
                .ends_with("plain is not in a Git repository."),
            "{}",
            outside.message
        );
        let empty = root.join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        assert!(
            std::process::Command::new("git")
                .arg("-C")
                .arg(&empty)
                .args(["init", "-q"])
                .status()
                .unwrap()
                .success()
        );
        let unborn = create_worktree(&empty, "x", &creations).await.unwrap_err();
        assert!(
            unborn.message.ends_with("empty has no commits yet."),
            "{}",
            unborn.message
        );
        let branches = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["branch", "--list"])
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&branches.stdout).lines().count(),
            2,
            "only main and the one worktree's branch"
        );
    }
}
