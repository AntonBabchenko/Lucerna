//! Structural guard: no test (or production) code mutates the process
//! environment via `std::env::set_var` / `remove_var`.
//!
//! On glibc, `setenv`/`unsetenv` can `realloc` the `environ` array while
//! another thread is inside `getenv` (e.g. `tempfile` reading `TMPDIR`) — a
//! data race that corrupts arbitrary heap under cargo's parallel test threads.
//! It caused a real, hard-to-trace `rust (ubuntu)` flake (an unrelated
//! self-contained test seeing a corrupted byte buffer). `std::env::set_var` is
//! `unsafe` as of the 2024 edition for exactly this reason.
//!
//! Test overrides now go through the in-process `test_seam` registry instead.
//! This guard keeps env mutation from creeping back in. See `docs/TESTING.md`.
//!
//! One exception: `platform::webview_env::prepare`. WebKitGTK takes its NVIDIA
//! switches only from the environment of this very process. The race needs a
//! second thread, so the call must come before there is one: the second test
//! holds it at the first statement of `run()`.

use std::fs;
use std::path::{Path, PathBuf};

/// The only file that may change the environment, and how many calls it has.
const BEFORE_ANY_THREAD: (&str, usize) = ("platform/webview_env.rs", 1);

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("read_dir") {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().map(|e| e == "rs").unwrap_or(false) {
            out.push(path);
        }
    }
}

#[test]
fn no_process_env_mutation_anywhere() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    rust_files(&root.join("src"), &mut files);
    rust_files(&root.join("tests"), &mut files);

    // This guard names the forbidden functions in its own assertion message, so
    // it must exempt itself; everything else is in scope (incl. other tests).
    let self_path = Path::new(file!());
    let self_name = self_path.file_name();

    let mut violations = Vec::new();
    let mut allowed = 0;
    for file in files {
        if file.file_name() == self_name {
            continue;
        }
        let content = fs::read_to_string(&file).expect("read rust file");
        for (i, line) in content.lines().enumerate() {
            if line.trim_start().starts_with("//") {
                continue; // skip comments (incl. the test_seam doc-comment refs)
            }
            if line.contains("set_var") || line.contains("remove_var") {
                if file.ends_with(BEFORE_ANY_THREAD.0) {
                    allowed += 1;
                    continue;
                }
                violations.push(format!("{}:{}", file.display(), i + 1));
            }
        }
    }

    assert!(
        violations.is_empty(),
        "process env mutation found — use the in-process `test_seam` registry \
         instead of std::env::set_var/remove_var (see docs/TESTING.md):\n{}",
        violations.join("\n"),
    );
    assert_eq!(
        allowed, BEFORE_ANY_THREAD.1,
        "calls in {}: one more needs the same proof, none means the exception \
         can go",
        BEFORE_ANY_THREAD.0
    );
}

#[test]
fn the_one_exception_runs_before_anything_else() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let code = |file: &str| -> String {
        fs::read_to_string(src.join(file))
            .expect("read rust file")
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert!(
        code("lib.rs").contains(
            "pub fn run() {\n#[cfg(target_os = \"linux\")]\nplatform::webview_env::prepare();\n"
        ),
        "platform::webview_env::prepare() must be the first statement of run()"
    );
    assert!(
        code("main.rs").contains("fn main() {\nlucerna_lib::run()"),
        "run() must be the first statement of main()"
    );
    let mut files = Vec::new();
    rust_files(&src, &mut files);
    let calls = files
        .iter()
        .filter_map(|file| fs::read_to_string(file).ok())
        .map(|text| text.matches("webview_env::prepare()").count())
        .sum::<usize>();
    assert_eq!(calls, 1, "prepare() is called from run() and nowhere else");
}
