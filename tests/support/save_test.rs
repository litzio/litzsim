use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::{self, Command};
use std::sync::atomic::{AtomicU64, Ordering};

/// Run the test body in a child with its own temporary directory.
pub fn run_in_isolated_process() -> bool {
    const TEST_NAME: &str = "LITZSIM_ISOLATED_SAVE_TEST";
    let thread = std::thread::current();
    let name = thread.name().expect("named test thread");
    if env::var(TEST_NAME).ok().as_deref() == Some(name) {
        return true;
    }

    // The environment of the parallel test harness stays shared and untouched.
    let temp = TestTemp::new();
    let output = Command::new(env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env(TEST_NAME, name)
        .env("TMP", &temp.0)
        .env("TEMP", &temp.0)
        .env("TMPDIR", &temp.0)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{name}: {}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    // Also catches a child invocation whose filter matched no test.
    assert!(
        fs::read_dir(temp.0.join("litzsim-locks"))
            .ok()
            .and_then(|mut entries| entries.next())
            .is_some_and(|entry| entry.is_ok()),
        "{name} did not create a save lock in its temporary directory",
    );
    false
}

struct TestTemp(PathBuf);

impl TestTemp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = env::temp_dir().join(format!("litzsim-save-test-{}-{id}", process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("create isolated temporary directory: {error}"),
            }
        }
    }
}

impl Drop for TestTemp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
