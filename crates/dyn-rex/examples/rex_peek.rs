//! Read-only hand check of the output reads: `cargo run -p dyn-rex --example
//! rex_peek <session_id> <block_id> [--show]`. Prints the shape of what the
//! island would read (sizes, whether a progress / error was found); the
//! peek, progress and error text only with `--show`.

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (Some(session), Some(block)) = (args.get(1), args.get(2)) else {
        eprintln!("usage: rex_peek <session_id> <block_id> [--show]");
        std::process::exit(2);
    };
    let show = args.iter().any(|a| a == "--show");
    let Some(bin) = dyn_rex::find_rex() else {
        eprintln!("rex not found");
        std::process::exit(1);
    };
    let t = std::time::Instant::now();
    let Some(out) = dyn_rex::output::read(&bin, None, session, block, dyn_core::peek::TAIL_BYTES, true) else {
        eprintln!("read failed");
        std::process::exit(1);
    };
    println!("read in {:?}: total {} B, tail {} B, partial {}, pwd {}", t.elapsed(), out.total, out.tail.len(), out.partial, out.pwd.is_some());
    let peek = dyn_core::peek::last_line(&out.tail, out.partial, dyn_core::peek::LINE_MAX);
    let progress = dyn_core::peek::progress(&out.tail, out.partial);
    let error = dyn_core::peek::first_error(&out.tail, out.partial);
    println!("peek: {} chars, progress: {}, error: {}", peek.as_deref().map_or(0, |p| p.chars().count()), progress.is_some(), error.is_some());
    if show {
        println!("peek: {peek:?}\nprogress: {progress:?}\nerror: {error:?}");
    }
}
