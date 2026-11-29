//! Test fixtures must establish their scope before creating any files or starting any services.

use std::io;
use std::path::{Component, Path};
use std::sync::OnceLock;

#[derive(Debug)]
enum Home {
    Missing,
    Isolated,
    Unsafe,
}

fn inherited_home() -> &'static Home {
    static HOME: OnceLock<Home> = OnceLock::new();
    HOME.get_or_init(|| {
        let Some(home) = std::env::var_os("FACADE_HOME") else {
            return Home::Missing;
        };
        if inside_temp(Path::new(&home), &std::env::temp_dir()).unwrap_or(false) {
            Home::Isolated
        } else {
            Home::Unsafe
        }
    })
}

fn inside_temp(home: &Path, temp: &Path) -> io::Result<bool> {
    if !home.is_absolute()
        || home
            .components()
            .any(|component| component == Component::ParentDir)
    {
        return Ok(false);
    }
    let temp = crate::files::real_path(temp)?;
    if temp.parent().is_none() {
        return Ok(false);
    }
    // The isolated home often does not exist until the test starts. Resolve its closest
    // existing ancestor, including any symlink, before accepting the remaining components.
    for ancestor in home.ancestors() {
        match std::fs::symlink_metadata(ancestor) {
            Ok(_) => {
                let home = crate::files::real_path(ancestor)?
                    .join(home.strip_prefix(ancestor).expect("ancestor of the home"));
                return Ok(home != temp && home.starts_with(&temp));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(error),
        }
    }
    Ok(false)
}

/// The scenario helper gives each child its own home. Refuse an inherited live home before
/// preparing that child, even where the child would not receive the inherited variable.
pub fn reject_live_home() {
    assert!(
        !matches!(inherited_home(), Home::Unsafe),
        "Refusing to run a Facade test because FACADE_HOME is outside the test's temporary directory. Use scripts/test-all.sh or scripts/test-all.ps1 to create an isolated test home."
    );
}

/// Unit tests use the runner's fallback home when they need one.
pub fn require_isolated_home() {
    reject_live_home();
    assert!(
        matches!(inherited_home(), Home::Isolated),
        "Refusing to run a Facade test without an explicit temporary FACADE_HOME. Use scripts/test-all.sh or scripts/test-all.ps1 to create one."
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fixture_accepts_a_private_home_and_rejects_a_real_home_or_a_link_outside() {
        let root = crate::test_folder::TestFolder::new("isolated-home");
        let (temp, outside) = (root.join("temporary"), root.join("outside"));
        std::fs::create_dir(&temp).unwrap();
        std::fs::create_dir(&outside).unwrap();
        assert!(inside_temp(&temp.join("home/.facade"), &temp).unwrap());
        assert!(!inside_temp(&outside.join(".facade"), &temp).unwrap());
        assert!(!inside_temp(&temp.join("../outside/.facade"), &temp).unwrap());
        assert!(!inside_temp(&temp, &temp).unwrap());
        #[cfg(unix)]
        {
            let alias = temp.join("alias");
            std::os::unix::fs::symlink(&outside, &alias).unwrap();
            assert!(!inside_temp(&alias.join(".facade"), &temp).unwrap());
        }
    }
}
