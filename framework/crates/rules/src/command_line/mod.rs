//! The words of a CLI's command line that come from its rule and the person's settings, not from
//! Facade Framework's wiring: what YOLO adds, the model and effort chosen, the session a resume names, and
//! the `clis` entries of `facade.json` that name each CLI. The rules layer puts these together
//! with the wiring's words in `compose`.

mod choices;
pub mod entries;
mod yolo;

pub use choices::Choices;
pub(crate) use yolo::toml_folder;
pub use yolo::{TrustQuestion, YoloRule};

/// Where a rule's `session.resume` takes the session's ID.
const SESSION_ID: &str = "${session_id}";

impl crate::Rule {
    /// Refuses an option of the rule's `arguments.standalone` among the words of a start, its
    /// entry's and its own, or the saved words a resume replays: a managed run needs what the
    /// option turns off, such as the extension that gives it Facade Framework's tools or reports
    /// its session.
    pub fn check_managed_options(&self, args: &[String]) -> Result<(), String> {
        let Some(standalone) = &self.arguments.standalone else {
            return Ok(());
        };
        match standalone
            .options
            .iter()
            .find(|option| !self.arguments.found(args, option).is_empty())
        {
            Some(option) => Err(format!(
                "{option} is for a standalone launch. Managed {} needs {}. Run {} directly with \
                 this option.",
                self.display_name, standalone.needs, self.program
            )),
            None => Ok(()),
        }
    }
}

/// Checks a rule's `session.resume`: it names the session exactly once and nothing else to fill in.
pub(crate) fn check_resume(resume: &[String]) -> Result<(), String> {
    let named: usize = resume
        .iter()
        .map(|arg| arg.matches(SESSION_ID).count())
        .sum();
    let other = resume
        .iter()
        .any(|arg| arg.contains('\0') || arg.replace(SESSION_ID, "").contains("${"));
    if named == 1 && !other {
        return Ok(());
    }
    Err(format!(
        "session.resume must name {SESSION_ID} exactly once and nothing else to fill in"
    ))
}

/// `resume` with `session` in the place it names, as literal text.
pub(crate) fn resume_args(resume: &[String], session: &str) -> Vec<String> {
    resume
        .iter()
        .map(|arg| arg.replacen(SESSION_ID, session, 1))
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::find;

    fn check(cli: &str, args: &[&str]) -> Result<(), String> {
        let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
        find(cli).unwrap().unwrap().check_managed_options(&args)
    }

    /// An option of a rule's `standalone` list is refused among a start's words or the words a
    /// resume replays, with what the managed run needs; the same text as another option's value or
    /// after the end of the options is not that option. A rule without the list refuses nothing.
    #[test]
    fn managed_options_refuse_what_only_a_standalone_launch_takes() {
        let pi = "is for a standalone launch. Managed Pi needs its built-in MCP extension. Run pi \
                  directly with this option.";
        assert_eq!(
            check("pi", &["--no-extensions"]),
            Err(format!("--no-extensions {pi}"))
        );
        assert_eq!(
            check("pi", &["--model", "m", "-ne", "--thinking", "high"]),
            Err(format!("-ne {pi}"))
        );
        assert_eq!(
            check("omp", &["--trusted-extension", "./mine.mjs"]),
            Err(
                "--trusted-extension is for a standalone launch. Managed Oh My Pi needs its \
                 session extension. Run omp directly with this option."
                    .into()
            )
        );
        for (cli, args) in [
            ("pi", &["--model", "m", "--thinking", "high"][..]),
            ("pi", &["--append-system-prompt", "--no-extensions"]),
            ("pi", &["--", "--no-extensions"]),
            ("omp", &["--extension", "./mine.mjs"]),
            ("claude", &["--no-extensions", "--trusted-extension", "x"]),
        ] {
            assert_eq!(check(cli, args), Ok(()), "{cli} {args:?}");
        }
    }
}
