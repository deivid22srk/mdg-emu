//! `xtask` — automação do projeto (`cargo xtask test-all`).

use std::process::Command;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let task = args.first().map(String::as_str).unwrap_or("help");
    let ok = match task {
        "test-all" => run_test_all(),
        "check" => run(&["check", "--workspace"], &[]),
        "lint" => run(
            &[
                "clippy",
                "--workspace",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ],
            &[],
        ),
        "fmt" => run(&["fmt", "--all"], &[]),
        _ => {
            println!("tarefas: test-all | check | lint | fmt");
            true
        }
    };
    if !ok {
        std::process::exit(1);
    }
}

/// Roda a suíte completa em headless: fmt check, clippy, testes.
fn run_test_all() -> bool {
    let jobs = std::env::var("CARGO_BUILD_JOBS").unwrap_or_else(|_| "2".into());
    let steps: &[&[&str]] = &[
        &["fmt", "--all", "--", "--check"],
        &[
            "clippy",
            "--workspace",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ],
        &["test", "--workspace"],
    ];
    for step in steps {
        println!("== cargo {} ==", step.join(" "));
        if !run(step, &[("CARGO_BUILD_JOBS", jobs.as_str())]) {
            return false;
        }
    }
    true
}

fn run(args: &[&str], envs: &[(&str, &str)]) -> bool {
    let mut cmd = Command::new("cargo");
    cmd.args(args);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    match cmd.status() {
        Ok(s) => s.success(),
        Err(e) => {
            eprintln!("falha ao executar cargo: {e}");
            false
        }
    }
}
