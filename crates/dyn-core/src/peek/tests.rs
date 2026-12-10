//! Samples are real tool output (paths and names redacted), escapes kept
//! where the tool colours by default.

use super::*;

fn err(tail: &str) -> Option<FirstError> {
    first_error(tail, false)
}

fn at(path: &str, line: u32, col: Option<u32>) -> Option<Location> {
    Some(Location { path: path.into(), line, col })
}

// ---------------------------------------------------------------- sanitising

#[test]
fn escapes_and_controls_are_removed() {
    assert_eq!(strip_escapes("\x1b[1m\x1b[92m   Compiling\x1b[0m demo"), "   Compiling demo");
    // OSC (a hyperlink, a title) ended by BEL or ST; its text is dropped.
    assert_eq!(strip_escapes("a\x1b]8;;https://x.test\x07link\x1b]8;;\x07b"), "alinkb");
    assert_eq!(strip_escapes("\x1b]0;title\x1b\\text"), "text");
    assert_eq!(strip_escapes("\x1b(Bplain\x1b=\x1b>"), "plain");
    // C1 CSI, NUL, BEL, backspace, DEL.
    assert_eq!(strip_escapes("\u{9b}31mred\0\x07\x08\x7f!"), "red!");
    // Bidi overrides and zero-width characters can't disguise the text.
    assert_eq!(strip_escapes("ok\u{202e}evil\u{2066}\u{200b}"), "okevil");
    assert_eq!(strip_escapes("a\tb"), "a b");
    // An escape cut off at the end of the read.
    assert_eq!(strip_escapes("done\x1b["), "done");
}

#[test]
fn carriage_returns_keep_the_last_rewrite() {
    let bar = "    Building [=>   ] 1/9: a\r\x1b[K    Building [===> ] 5/9: b\r";
    assert_eq!(screen_lines(bar), ["    Building [===> ] 5/9: b"]);
    assert_eq!(screen_lines("a\r\nb\n"), ["a", "b", ""]);
}

#[test]
fn the_peek_is_the_last_non_empty_line() {
    let tail = "   Compiling serde v1.0.228\n   Compiling dyn-core v0.2.0\n\n  \n";
    assert_eq!(last_line(tail, false, 80).as_deref(), Some("Compiling dyn-core v0.2.0"));
    // Whitespace collapsed, long lines cut with an ellipsis.
    assert_eq!(last_line("a    b\t\tc\n", false, 80).as_deref(), Some("a b c"));
    let long = "x".repeat(300);
    let l = last_line(&long, false, 40).unwrap();
    assert_eq!(l.chars().count(), 40);
    assert!(l.ends_with('…'));
    // A read from an offset drops its first, partial line.
    assert_eq!(last_line("tial line", true, 80), None);
    assert_eq!(last_line("tial line\nwhole", true, 80).as_deref(), Some("whole"));
    assert_eq!(last_line("\n \n\x1b[0m\n", false, 80), None);
    // Escapes never reach the card.
    let l = last_line("\x1b[32m✓\x1b[0m 12 tests \x1b]0;t\x07passed\n", false, 80).unwrap();
    assert_eq!(l, "✓ 12 tests passed");
}

// ---------------------------------------------------------------- progress

fn prog(tail: &str) -> Option<(String, f32)> {
    progress(tail, false).map(|p| (p.label, p.fraction))
}

#[test]
fn cargo_building_bar() {
    let tail = "\x1b[1m\x1b[92m   Compiling\x1b[0m objc2-app-kit v0.3.2\n\x1b[1m\x1b[36m    Building\x1b[0m [=======================>   ] 410/432: dyn-core, objc2-app-kit\r";
    let (label, f) = prog(tail).unwrap();
    assert_eq!(label, "410/432");
    assert!((f - 410.0 / 432.0).abs() < 1e-6);
    // The bar line under a "Compiling" line printed after it still counts.
    let tail = "    Building [=====>         ] 12/80: serde\n   Compiling regex v1.13.2\n";
    assert_eq!(prog(tail).unwrap().0, "12/80");
}

#[test]
fn bracketed_counters() {
    // ninja
    assert_eq!(prog("[12/345] Building CXX object src/CMakeFiles/app.dir/main.cpp.o\n").unwrap().0, "12/345");
    // docker buildx
    assert_eq!(prog(" => [3/7] RUN npm ci                                   12.3s\n").unwrap().0, "3/7");
    assert_eq!(prog("#5 [2/4] FROM docker.io/library/node:22\n").unwrap().0, "2/4");
    // A counter in parentheses, only on the last line.
    assert_eq!(prog("Downloading packages (3/10)\n").unwrap().0, "3/10");
    assert_eq!(prog("step (3/10)\nanother line\n"), None);
    // Nonsense counters: none.
    assert_eq!(prog("[5/0] x\n"), None);
    assert_eq!(prog("[9/3] x\n"), None);
}

#[test]
fn test_runner_counters() {
    // Jest
    let (label, f) = prog("Tests:       1 failed, 5 passed, 12 total\nTime:        3.2 s\n").unwrap();
    assert_eq!(label, "6/12");
    assert!((f - 0.5).abs() < 1e-6);
    // Vitest's running summary.
    assert_eq!(prog(" Test Files  2 passed | 1 failed (12)\n      Tests  31 passed | 2 skipped (40)\n   Start at  10:31:02\n").unwrap().0, "33/40");
}

#[test]
fn percentages() {
    // tqdm / pip
    assert_eq!(prog(" 45%|████▌     | 45/100 [00:01<00:01, 44.1it/s]\n").unwrap().0, "45%");
    // Gradle
    assert_eq!(prog("<=========----> 72% EXECUTING [12s]\n").unwrap().0, "72%");
    // webpack
    let p = progress("[webpack.Progress] 12.5% building 3/5 modules\n", false).unwrap();
    assert_eq!(p.label, "12%");
    assert!((p.fraction - 0.125).abs() < 1e-6);
    assert_eq!(p.percent(), "12%");
    // Over 100, inside a word, or not on the last line: none.
    assert_eq!(prog("used 250% CPU\n"), None);
    assert_eq!(prog("progress 45%\nCompiling foo\n"), None);
    assert_eq!(prog("v1.5%x\n").map(|p| p.0), None);
}

#[test]
fn unknown_output_has_no_progress() {
    for tail in [
        "",
        "Listening on http://localhost:3000\n",
        "Progress: resolved 412, reused 400, downloaded 2, added 0\n",
        "⠙ reify:typescript: timing reifyNode\n",
        "Date: 12/10/2026\n",
        "   Compiling dyn-core v0.2.0\n",
    ] {
        assert_eq!(prog(tail), None, "{tail:?}");
    }
}

// ---------------------------------------------------------------- first error

/// `cargo build --color=always` on a type error (real output).
const CARGO_E0308: &str = "\x1b[1m\x1b[92m   Compiling\x1b[0m demo v0.1.0 (/Users/someone/demo)
\x1b[1m\x1b[91merror[E0308]\x1b[0m\x1b[1m: mismatched types\x1b[0m
 \x1b[1m\x1b[94m--> \x1b[0msrc/main.rs:2:18
  \x1b[1m\x1b[94m|\x1b[0m
\x1b[1m\x1b[94m2\x1b[0m \x1b[1m\x1b[94m|\x1b[0m     let x: i32 = \"a\";
  \x1b[1m\x1b[94m|\x1b[0m            \x1b[1m\x1b[94m---\x1b[0m   \x1b[1m\x1b[91m^^^\x1b[0m \x1b[1m\x1b[91mexpected `i32`, found `&str`\x1b[0m

\x1b[1mFor more information about this error, try `rustc --explain E0308`.\x1b[0m
\x1b[1m\x1b[91merror\x1b[0m: could not compile `demo` (bin \"demo\") due to 1 previous error
";

#[test]
fn rustc_error_with_its_location() {
    let e = err(CARGO_E0308).unwrap();
    assert_eq!(e.message, "error[E0308]: mismatched types");
    assert_eq!(e.location, at("src/main.rs", 2, Some(18)));
}

#[test]
fn rustc_error_without_a_code_and_warnings_first() {
    let tail = "warning: unused variable: `y`
 --> src/lib.rs:3:9
  |
error: cannot find macro `prntln` in this scope
 --> crates/app/src/main.rs:10:5
   |
10 |     prntln!(\"x\");
error: could not compile `app` (bin \"app\") due to 1 previous error
";
    let e = err(tail).unwrap();
    assert_eq!(e.message, "error: cannot find macro `prntln` in this scope");
    assert_eq!(e.location, at("crates/app/src/main.rs", 10, Some(5)));
    // Only cargo's summary: it is not the error, and there is nothing better.
    let e = err("error: could not compile `app` due to 2 previous errors\n");
    assert_eq!(e, None);
}

#[test]
fn rust_test_panic() {
    // `cargo test` on Rust 1.9x (thread id in the panic line; real output).
    let tail = "running 1 test
test t ... FAILED

failures:

---- t stdout ----

thread 't' (2243649) panicked at src/main.rs:6:10:
assertion `left == right` failed
  left: 1
 right: 2
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace


failures:
    t

test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

\x1b[1m\x1b[91merror\x1b[0m: test failed, to rerun pass `--bin demo`
";
    let e = err(tail).unwrap();
    assert_eq!(e.message, "assertion `left == right` failed");
    assert_eq!(e.location, at("src/main.rs", 6, Some(10)));
    // The older one-line form.
    let e = err("thread 'main' panicked at 'index out of bounds', src/lib.rs:4:5\n").unwrap();
    assert_eq!((e.message.as_str(), e.location), ("index out of bounds", at("src/lib.rs", 4, Some(5))));
}

#[test]
fn typescript_both_forms() {
    let e = err("src/app.ts(12,5): error TS2322: Type 'string' is not assignable to type 'number'.\n").unwrap();
    assert_eq!(e.message, "TS2322: Type 'string' is not assignable to type 'number'.");
    assert_eq!(e.location, at("src/app.ts", 12, Some(5)));
    // `tsc --pretty` (colours on).
    let tail = "\x1b[96msrc/components/List.tsx\x1b[0m:\x1b[93m41\x1b[0m:\x1b[93m7\x1b[0m - \x1b[91merror\x1b[0m\x1b[90m TS2741: \x1b[0mProperty 'id' is missing in type '{}'.\n\n\x1b[7m41\x1b[0m       <Row />\n\nFound 1 error in src/components/List.tsx\x1b[90m:41\x1b[0m\n";
    let e = err(tail).unwrap();
    assert_eq!(e.message, "TS2741: Property 'id' is missing in type '{}'.");
    assert_eq!(e.location, at("src/components/List.tsx", 41, Some(7)));
}

#[test]
fn eslint_stylish_and_unix() {
    let tail = "
/Users/someone/web/src/App.jsx
  3:10  warning  'useMemo' is defined but never used  no-unused-vars
  12:5  error    'fetchData' is not defined           no-undef

✖ 2 problems (1 error, 1 warning)
";
    let e = err(tail).unwrap();
    assert_eq!(e.message, "'fetchData' is not defined");
    assert_eq!(e.location, at("/Users/someone/web/src/App.jsx", 12, Some(5)));
    let e = err("src/a.js:1:7: 'x' is assigned a value but never used. [Error/no-unused-vars]\n").unwrap();
    assert_eq!(e.message, "'x' is assigned a value but never used.");
    assert_eq!(e.location, at("src/a.js", 1, Some(7)));
}

#[test]
fn c_and_go() {
    let e = err("main.c: In function 'main':\nmain.c:5:3: error: 'y' undeclared (first use in this function)\n").unwrap();
    assert_eq!(e.message, "error: 'y' undeclared (first use in this function)");
    assert_eq!(e.location, at("main.c", 5, Some(3)));
    let e = err("# example.com/app\n./main.go:12:2: undefined: fooBar\n").unwrap();
    assert_eq!(e.message, "undefined: fooBar");
    assert_eq!(e.location, at("./main.go", 12, Some(2)));
    let tail = "=== RUN   TestSum\n--- FAIL: TestSum (0.00s)\n    sum_test.go:9: Sum(1, 2) = 4; want 3\nFAIL\nexit status 1\nFAIL\texample.com/app\t0.002s\n";
    let e = err(tail).unwrap();
    assert_eq!(e.message, "Sum(1, 2) = 4; want 3");
    assert_eq!(e.location, at("sum_test.go", 9, None));
}

#[test]
fn vitest_failure() {
    let tail = " ❯ src/math.test.ts (2 tests | 1 failed) 4ms
   × adds > two numbers 3ms

⎯⎯⎯⎯⎯⎯⎯ Failed Tests 1 ⎯⎯⎯⎯⎯⎯⎯

 FAIL  src/math.test.ts > adds > two numbers
AssertionError: expected 3 to be 4 // Object.is equality

- Expected
+ Received

- 4
+ 3

 ❯ src/math.test.ts:6:19
      4|   it('two numbers', () => {
      5|     expect(add(1, 2)).toBe(4)
";
    let e = err(tail).unwrap();
    assert_eq!(e.message, "AssertionError: expected 3 to be 4 // Object.is equality");
    assert_eq!(e.location, at("src/math.test.ts", 6, Some(19)));
}

#[test]
fn jest_failure() {
    let tail = " FAIL  src/sum.test.js
  ● sum › adds two numbers

    expect(received).toBe(expected) // Object.is equality

    Expected: 4
    Received: 3

      3 | test('adds two numbers', () => {
    > 4 |   expect(sum(1, 2)).toBe(4);
        |                     ^

      at Object.toBe (src/sum.test.js:4:21)
      at Promise.then.completed (node_modules/jest-circus/build/utils.js:298:28)

Tests:       1 failed, 1 total
";
    let e = err(tail).unwrap();
    assert_eq!(e.message, "expect(received).toBe(expected) // Object.is equality");
    assert_eq!(e.location, at("src/sum.test.js", 4, Some(21)));
}

#[test]
fn pytest_failure() {
    let tail = "____________________________ test_answer _____________________________

    def test_answer():
>       assert inc(3) == 5
E       assert 4 == 5
E        +  where 4 = inc(3)

tests/test_sample.py:6: AssertionError
=========================== short test summary info ============================
FAILED tests/test_sample.py::test_answer - assert 4 == 5
";
    let e = err(tail).unwrap();
    assert_eq!(e.message, "assert 4 == 5");
    assert_eq!(e.location, at("tests/test_sample.py", 6, None));
    // Only the short summary in the tail: its message, and no line.
    let e = err("FAILED tests/test_x.py::test_y - KeyError: 'id'\n").unwrap();
    assert_eq!((e.message.as_str(), e.location), ("KeyError: 'id'", None));
}

#[test]
fn python_traceback() {
    let tail = "Traceback (most recent call last):
  File \"/Users/someone/app/main.py\", line 14, in <module>
    main()
  File \"/Users/someone/app/main.py\", line 9, in main
    load(\"cfg.toml\")
  File \"app/config.py\", line 3, in load
    raise ValueError(\"bad config\")
ValueError: bad config
";
    let e = err(tail).unwrap();
    assert_eq!(e.message, "ValueError: bad config");
    assert_eq!(e.location, at("app/config.py", 3, None));
}

#[test]
fn generic_fallbacks() {
    let e = err("> build\n> vite build\n\nnpm ERR! Missing script: \"biuld\"\n").unwrap();
    assert_eq!((e.message.as_str(), e.location), ("npm ERR! Missing script: \"biuld\"", None));
    let e = err("Starting...\nError: Cannot find module 'left-pad'\n").unwrap();
    assert_eq!(e.message, "Error: Cannot find module 'left-pad'");
    assert_eq!(err("all good\n"), None);
    assert_eq!(err(""), None);
}

#[test]
fn the_first_error_wins_and_lines_are_clean() {
    let tail = "src/a.ts(1,1): error TS1005: ';' expected.\nsrc/b.ts(2,2): error TS1005: ',' expected.\n";
    assert_eq!(err(tail).unwrap().location, at("src/a.ts", 1, Some(1)));
    // A long message is cut; escapes and bidi tricks never get through.
    let tail = format!("error[E0599]: no method named `x` found{}\u{202e}\x1b[0m\n --> src/l.rs:1:1\n", " y".repeat(200));
    let e = err(&tail).unwrap();
    assert!(e.message.chars().count() <= LINE_MAX);
    assert!(!e.message.contains('\u{202e}') && !e.message.contains('\x1b'));
}

#[test]
fn implausible_paths_are_not_locations() {
    for p in ["~/x.rs", "-rf", "https://x.test/a.rs", "<anon>", "a\u{202e}b.rs", ""] {
        assert_eq!(plausible_path(p), None, "{p:?}");
    }
    let e = err("error[E0308]: x\n --> <anon>:1:1\n").unwrap();
    assert_eq!(e.location, None);
}

// ---------------------------------------------------------------- files

#[test]
fn pwd_from_osc7_and_plain_paths() {
    // A POSIX path is this Mac's directory; on Windows one without a drive is not absolute.
    let posix = |p: &str| cfg!(unix).then(|| PathBuf::from(p));
    assert_eq!(pwd_dir("file://Mac.local/Users/a/my%20proj", "Mac"), posix("/Users/a/my proj"));
    assert_eq!(pwd_dir("file:///Users/a/x", ""), posix("/Users/a/x"));
    assert_eq!(pwd_dir("file://localhost/tmp", "Mac"), posix("/tmp"));
    assert_eq!(pwd_dir("/Users/a/x", "Mac"), posix("/Users/a/x"));
    // Another machine's directory (a remote Rex host), a relative one, bad escapes.
    assert_eq!(pwd_dir("file://buildbox/home/a", "Mac"), None);
    assert_eq!(pwd_dir("file://buildbox/home/a", ""), None);
    assert_eq!(pwd_dir("relative/dir", "Mac"), None);
    assert_eq!(pwd_dir("file:///a%2", ""), None);
    assert_eq!(pwd_dir("file:///a%0Ab", ""), None);
    assert_eq!(pwd_dir("", ""), None);
    // Windows: OSC 7's `file:///C:/…` is the path with its drive.
    assert_eq!(url_path("/C:/Users/a/my proj"), "C:/Users/a/my proj");
    assert_eq!(url_path("/Users/a"), "/Users/a");
    assert_eq!(url_path("/C:"), "/C:");
    if cfg!(windows) {
        assert_eq!(pwd_dir("file:///C:/Users/a/my%20proj", ""), Some(PathBuf::from("C:/Users/a/my proj")));
        assert_eq!(pwd_dir(r"C:\Users\a", "PC"), Some(PathBuf::from(r"C:\Users\a")));
    }
}

#[cfg(unix)]
#[test]
fn files_resolve_only_inside_the_directory() {
    let base = std::env::temp_dir().join(format!("dyn-peek-{}", std::process::id()));
    let dir = base.join("proj");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(dir.join("run.command"), "echo hi\n").unwrap();
    std::fs::write(base.join("secret.rs"), "x\n").unwrap();
    std::os::unix::fs::symlink(base.join("secret.rs"), dir.join("src/link.rs")).unwrap();
    let real = dir.canonicalize().unwrap();

    assert_eq!(resolve(&dir, "src/main.rs"), Some(real.join("src/main.rs")));
    assert_eq!(resolve(&dir, "./src/main.rs"), Some(real.join("src/main.rs")));
    let abs = real.join("src/main.rs");
    assert_eq!(resolve(&dir, abs.to_str().unwrap()), Some(abs.clone()));
    // Outside the directory: `..`, an absolute path elsewhere, a symlink out.
    assert_eq!(resolve(&dir, "../secret.rs"), None);
    assert_eq!(resolve(&dir, base.join("secret.rs").to_str().unwrap()), None);
    assert_eq!(resolve(&dir, "src/link.rs"), None);
    // Missing, a directory, a kind that would run.
    assert_eq!(resolve(&dir, "src/nope.rs"), None);
    assert_eq!(resolve(&dir, "src"), None);
    assert_eq!(resolve(&dir, "run.command"), None);
    // A relative working directory is never trusted.
    assert_eq!(resolve(Path::new("proj"), "src/main.rs"), None);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn only_source_and_text_files_open() {
    for ok in ["a.rs", "b.TS", "c.py", "d.go", "Cargo.toml", "README.md"] {
        assert!(openable(Path::new(ok)), "{ok}");
    }
    for no in ["a.command", "b.sh", "c.app", "d.jar", "e.html", "f.webloc", "g.terminal", "h.pkg", "i", "j.scpt", "k.workflow", "l.svg"] {
        assert!(!openable(Path::new(no)), "{no}");
    }
}

#[test]
fn vscode_urls_are_encoded() {
    assert_eq!(vscode_url(Path::new("/Users/a/my proj/src/x.rs"), 42, Some(5)).as_deref(), Some("vscode://file/Users/a/my%20proj/src/x.rs:42:5"));
    assert_eq!(vscode_url(Path::new("/a/b#c?.rs"), 1, None).as_deref(), Some("vscode://file/a/b%23c%3F.rs:1"));
    assert_eq!(vscode_url(Path::new("rel/x.rs"), 1, None), None);
    // Windows: the drive stays readable, separators turn into slashes, the verbatim prefix goes.
    assert_eq!(vscode_url(Path::new(r"\\?\C:\Users\a b\x.rs"), 3, Some(2)).as_deref(), Some("vscode://file/C:/Users/a%20b/x.rs:3:2"));
    assert_eq!(vscode_url(Path::new(r"C:\p\x.rs"), 1, None).as_deref(), Some("vscode://file/C:/p/x.rs:1"));
    assert_eq!(plain_path(Path::new(r"\\?\D:\x")), PathBuf::from(r"D:\x"));
    assert_eq!(plain_path(Path::new(r"\\?\UNC\h\s")), PathBuf::from(r"\\?\UNC\h\s"));
}
