use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

const BUDGET_FILE: &str = "tests/comment-budget.txt";
const EXEMPT: [&str; 1] = ["// SAFETY:"];

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn sources() -> Vec<PathBuf> {
    fn walk(directory: &Path, found: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(directory) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, found);
            } else if matches!(
                path.extension().and_then(|extension| extension.to_str()),
                Some("rs" | "js" | "cjs" | "html")
            ) {
                found.push(path);
            }
        }
    }
    let mut found = vec![root().join("build.rs")];
    walk(&root().join("src"), &mut found);
    walk(&root().join("tests"), &mut found);
    walk(&root().join("browser-connector"), &mut found);
    found.sort();
    found
}

fn relative(path: &Path) -> String {
    path.strip_prefix(root())
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn count(text: &str) -> usize {
    text.lines()
        .filter(|line| {
            let line = line.trim_start();
            line.starts_with("//") && !EXEMPT.iter().any(|prefix| line.starts_with(prefix))
        })
        .count()
}

fn budgets() -> BTreeMap<String, usize> {
    fs::read_to_string(root().join(BUDGET_FILE))
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'))
        .map(|line| {
            let (file, count) = line
                .rsplit_once(' ')
                .unwrap_or_else(|| panic!("malformed budget line: {line}"));
            (
                file.trim().to_owned(),
                count
                    .trim()
                    .parse()
                    .unwrap_or_else(|_| panic!("malformed budget line: {line}")),
            )
        })
        .collect()
}

fn counts() -> BTreeMap<String, usize> {
    sources()
        .into_iter()
        .filter_map(|path| {
            let text = fs::read_to_string(&path).ok()?;
            let count = count(&text);
            (count > 0).then(|| (relative(&path), count))
        })
        .collect()
}

#[test]
fn comment_budget_never_grows() {
    let actual = counts();
    let budgets = budgets();
    let mut problems = Vec::new();
    for (file, budget) in &budgets {
        match actual.get(file) {
            Some(&count) if count > *budget => {
                problems.push(format!("{file}: {count} comments, budget {budget}"));
            }
            None => problems.push(format!("{file}: budget {budget}, no comments left")),
            Some(_) => {}
        }
    }
    for (file, count) in &actual {
        if !budgets.contains_key(file) {
            problems.push(format!("{file}: {count} comments, no budget"));
        }
    }
    assert!(
        problems.is_empty(),
        "code comments are budgeted; move rationale to docs/adr/ instead of commenting code.\n\
         budgets only shrink: delete the comment, then run\n\
         `UPDATE_COMMENT_BUDGET=1 cargo test --locked comment_budget`\n\
         {}",
        problems.join("\n ")
    );
}

#[test]
#[ignore]
fn update_comment_budget() {
    let actual = counts();
    let previous = budgets();
    for (file, count) in &actual {
        let allowed = previous.get(file).copied().unwrap_or(0);
        assert!(
            *count <= allowed,
            "{file}: {count} comments exceed the {allowed} budget; comments may only be removed"
        );
    }
    let body: String = actual
        .iter()
        .map(|(file, count)| format!("{file} {count}\n"))
        .collect();
    fs::write(root().join(BUDGET_FILE), body).expect("write comment budget");
}
