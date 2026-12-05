use std::env;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn workspace_root() -> Result<PathBuf, String> {
    if let Ok(manifest_dir) = env::var("CARGO_MANIFEST_DIR") {
        let candidate = Path::new(&manifest_dir).join("../..");
        if candidate.join("Cargo.toml").is_file() {
            return Ok(candidate);
        }
    }
    let cwd = env::current_dir().map_err(|e| format!("cannot read cwd: {e}"))?;
    Ok(cwd)
}

fn parse_args() -> Result<(String, PathBuf), String> {
    let mut args = env::args().skip(1);
    let Some(cmd) = args.next() else {
        return Err("usage: contractgen <generate|check> [--root <dir>]".to_owned());
    };
    let mut root = workspace_root()?;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--root" => {
                let Some(dir) = args.next() else {
                    return Err("--root requires a directory path".to_owned());
                };
                root = PathBuf::from(dir);
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    Ok((cmd, root))
}

fn main() -> ExitCode {
    let (cmd, root) = match parse_args() {
        Ok(parsed) => parsed,
        Err(msg) => {
            eprintln!("contractgen: {msg}");
            return ExitCode::from(2);
        }
    };

    let result = match cmd.as_str() {
        "generate" => contractgen::generate(&root),
        "check" => contractgen::check(&root),
        other => Err(format!(
            "unknown subcommand `{other}` (expected `generate` or `check`)"
        )),
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("contractgen: {msg}");
            ExitCode::FAILURE
        }
    }
}
