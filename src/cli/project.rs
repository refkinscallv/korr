//! `korr new`: creates a full-stack starter project.

use super::*;

const TEMPLATE_MAIN: &str = include_str!("../../examples/starter/main.krr");
const TEMPLATE_VIEWS: &str = include_str!("../../examples/starter/views.krr");
const TEMPLATE_TEST: &str = include_str!("../../examples/starter/app_test.krr");
const TEMPLATE_CSS: &str = include_str!("../../examples/starter/public/style.css");
const TEMPLATE_FAVICON: &str = include_str!("../../examples/starter/public/favicon.svg");

pub(super) fn new_project(name: &str) -> i32 {
    let dir = Path::new(name);
    if dir.exists() {
        eprintln!("error: '{}' already exists", name);
        return 1;
    }
    let write = |rel: &str, content: &str| -> std::io::Result<()> {
        let p = dir.join(rel);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(p, content)
    };
    let result = write("main.krr", TEMPLATE_MAIN)
        .and_then(|_| write("views.krr", TEMPLATE_VIEWS))
        .and_then(|_| write("app_test.krr", TEMPLATE_TEST))
        .and_then(|_| write("public/style.css", TEMPLATE_CSS))
        .and_then(|_| write("public/favicon.svg", TEMPLATE_FAVICON));
    if let Err(e) = result {
        eprintln!("error: cannot create project: {}", e);
        return 1;
    }
    println!(
        "Created {name}/\n\n  cd {name}\n  korr main.krr        # start the dev server on http://localhost:8080\n  korr test            # run the tests\n  korr build main.krr  # ship a single executable"
    );
    0
}
