//! Tools the unit tests of every part of the daemon share.

#[cfg(test)]
pub(crate) mod test_folder {
    use std::ffi::OsStr;
    use std::io::ErrorKind;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// An empty folder in the system's temporary directory, removed with its contents on drop.
    /// Tests using the same label receive separate folders.
    pub(crate) struct TestFolder(PathBuf);

    impl TestFolder {
        pub(crate) fn new(name: &str) -> TestFolder {
            facade_base::test_support::require_isolated_home();
            static NEXT_FOLDER: AtomicUsize = AtomicUsize::new(0);
            let temp = std::env::temp_dir();
            let pid = std::process::id();
            loop {
                let id = NEXT_FOLDER.fetch_add(1, Ordering::Relaxed);
                let path = temp.join(format!("facade-{name}-{pid}-{id}"));
                match std::fs::create_dir(&path) {
                    Ok(()) => return TestFolder(path),
                    Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                    Err(error) => panic!("could not create a temporary test folder: {error}"),
                }
            }
        }
    }

    impl std::ops::Deref for TestFolder {
        type Target = Path;

        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl AsRef<Path> for TestFolder {
        fn as_ref(&self) -> &Path {
            &self.0
        }
    }

    impl AsRef<OsStr> for TestFolder {
        fn as_ref(&self) -> &OsStr {
            self.0.as_os_str()
        }
    }

    impl Drop for TestFolder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn test_folders_with_the_same_label_are_independent() {
        let first = TestFolder::new("same-label");
        let second = TestFolder::new("same-label");
        assert_ne!(&*first, &*second);
        drop(second);
        assert!(first.is_dir());
    }
}
