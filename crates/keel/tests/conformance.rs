use assert_cmd::Command;
use rusqlite::Connection;
use rust_xlsxwriter::Workbook;
use serde_json::Value;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

fn keel() -> Result<Command, Box<dyn std::error::Error>> {
    Ok(Command::cargo_bin("keel")?)
}

fn assert_zero_ansi(bytes: &[u8]) {
    assert!(
        !bytes.windows(2).any(|window| window == b"\x1b["),
        "output contains ANSI escape sequences"
    );
}

fn run_agent_json(args: &[String]) -> Result<Value, Box<dyn std::error::Error>> {
    let output = keel()?.args(args).output()?;
    assert_zero_ansi(&output.stdout);
    if !output.status.success() {
        return Err(format!(
            "command failed: {args:?}; stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    Ok(serde_json::from_slice(&output.stdout)?)
}

fn write(path: &Path, content: &str) -> std::io::Result<()> {
    fs::write(path, content)
}

fn make_sqlite(path: &Path) -> rusqlite::Result<()> {
    let conn = Connection::open(path)?;
    conn.execute_batch(
        "CREATE TABLE customers (id INTEGER PRIMARY KEY, email TEXT NOT NULL);
         CREATE TABLE orders (id INTEGER PRIMARY KEY, customer_id INTEGER NOT NULL, total REAL NOT NULL);
         INSERT INTO customers VALUES (1, 'ada@example.com'), (2, 'grace@example.com');
         INSERT INTO orders VALUES (1, 1, 120.50), (2, 2, 80.00);",
    )
}

fn write_lgbm_model(path: &Path) -> std::io::Result<()> {
    write(
        path,
        r#"tree
version=v4
num_class=1
num_tree_per_iteration=1
label_index=0
max_feature_idx=1
objective=binary sigmoid:1
feature_names=feature_value segment
feature_infos=[0.0:10.0] -1:0:1

Tree=0
num_leaves=2
num_cat=0
split_feature=0
split_gain=20.0
threshold=3.0
decision_type=2
left_child=-1
right_child=-2
leaf_value=-0.5 0.5
leaf_count=30 30
internal_count=60
is_linear=0
shrinkage=1

end of trees
"#,
    )
}

#[test]
fn global_format_placement_conforms_for_all_engines_and_canvas_pack()
-> Result<(), Box<dyn std::error::Error>> {
    let verbs = [
        "data", "sql", "load", "fetch", "run", "stat", "map", "pg", "lite", "mask", "sheet",
        "audit", "score", "drift", "eval", "text", "fea",
    ];
    for verb in verbs {
        for args in [
            vec![
                String::from("--format"),
                String::from("agent"),
                verb.into(),
                String::from("skill"),
            ],
            vec![
                verb.into(),
                String::from("--format"),
                String::from("agent"),
                String::from("skill"),
            ],
            vec![
                verb.into(),
                String::from("skill"),
                String::from("--format"),
                String::from("agent"),
            ],
        ] {
            keel()?.args(&args).assert().success();
        }
    }
    for args in [
        vec!["--format", "agent", "pack", "canvas", "skill"],
        vec!["pack", "canvas", "--format", "agent", "skill"],
        vec!["pack", "canvas", "skill", "--format", "agent"],
        vec!["dapkeel", "--format", "agent", "skill"],
    ] {
        keel()?.args(args).assert().success();
    }
    keel()?.args(["canvas", "skill"]).assert().failure();
    Ok(())
}

#[test]
fn representative_live_agent_output_is_json_and_zero_ansi() -> Result<(), Box<dyn std::error::Error>>
{
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path();
    let csv = root.join("orders.csv");
    write(
        &csv,
        "customer_id,email,orders,revenue\n1,ada@example.com,4,120.5\n2,grace@example.com,2,80.0\n3,linus@example.com,1,25.0\n",
    )?;
    let events = root.join("events.jsonl");
    write(
        &events,
        "{\"customer_id\":1,\"revenue\":10.5,\"status\":\"paid\"}\n{\"customer_id\":2,\"revenue\":20,\"status\":\"refunded\"}\n",
    )?;
    let contract = root.join("orders.yaml");
    keel()?
        .args([
            "data",
            "infer",
            events.to_str().expect("utf8 path"),
            "--contract-format",
            "odcs",
            "-o",
            contract.to_str().expect("utf8 path"),
        ])
        .assert()
        .success();
    let query = root.join("orders.sql");
    write(
        &query,
        "SELECT customer_id, revenue FROM orders WHERE revenue >= 0\n",
    )?;
    let db = root.join("commerce.db");
    make_sqlite(&db)?;
    let xlsx = root.join("orders.xlsx");
    let mut workbook = Workbook::new();
    let sheet = workbook.add_worksheet();
    sheet.write_string(0, 0, "customer_id").expect("write xlsx");
    sheet.write_string(0, 1, "revenue").expect("write xlsx");
    sheet.write_number(1, 0, 1.0).expect("write xlsx");
    sheet.write_number(1, 1, 120.5).expect("write xlsx");
    workbook.save(&xlsx).expect("save xlsx");
    let spec = root.join("features.toml");
    keel()?
        .args(["fea", "init", "--out", spec.to_str().expect("utf8 path")])
        .assert()
        .success();
    let ml = root.join("ml.csv");
    let mut ml_rows = String::from("customer_id,feature_value,churn_score,churned,segment\n");
    for index in 0..30 {
        ml_rows.push_str(&format!(
            "{},{},{},{},{}\n",
            index + 1,
            2 + (index % 5),
            0.2 + (index % 4) as f64 * 0.1,
            if index % 4 == 3 { 1 } else { 0 },
            if index % 2 == 0 {
                "small"
            } else {
                "enterprise"
            }
        ));
    }
    write(&ml, &ml_rows)?;
    let predictions = root.join("predictions.csv");
    let mut prediction_rows =
        String::from("churned,churn_probability,baseline_probability,segment\n");
    for index in 0..40 {
        let churned = if index < 12 { 1 } else { 0 };
        let probability = if churned == 1 { 0.75 } else { 0.2 };
        prediction_rows.push_str(&format!(
            "{churned},{probability},0.4,{}\n",
            if index % 2 == 0 {
                "small"
            } else {
                "enterprise"
            }
        ));
    }
    write(&predictions, &prediction_rows)?;
    let tickets = root.join("tickets.csv");
    let mut ticket_rows = String::from("id,ticket_text,category\n");
    let samples = [
        ("billing invoice payment refund charge order", "billing"),
        ("shipping delivery package tracking warehouse", "shipping"),
        ("login password account access authentication", "account"),
    ];
    let mut id = 1;
    for (text, label) in samples {
        for index in 0..6 {
            ticket_rows.push_str(&format!("{id},\"{text} issue {index}\",{label}\n"));
            id += 1;
        }
    }
    write(&tickets, &ticket_rows)?;
    let model = root.join("model.txt");
    write_lgbm_model(&model)?;
    let pipeline = root.join("pipeline.toml");
    write(
        &pipeline,
        r#"[pipeline]
name = "orders"
max_parallel = 2

[[steps]]
id = "extract_orders"
kind = "shell"
cmd = "echo extract"

[[steps]]
id = "validate_orders"
kind = "shell"
depends_on = ["extract_orders"]
cmd = "echo validate"
"#,
    )?;
    let baseline = root.join("baseline.json");
    let text_model = root.join("tickets.tk.json");

    let db_text = db.display().to_string();
    let sqlite_url = format!("sqlite://{}", db.display());
    let cases: Vec<Vec<String>> = vec![
        vec![
            String::from("mask"),
            String::from("scan"),
            csv.display().to_string(),
            String::from("--format"),
            String::from("agent"),
        ],
        vec![
            String::from("sheet"),
            String::from("inspect"),
            xlsx.display().to_string(),
            String::from("--format"),
            String::from("agent"),
        ],
        vec![
            String::from("stat"),
            String::from("profile"),
            csv.display().to_string(),
            String::from("--format"),
            String::from("agent"),
        ],
        vec![
            String::from("map"),
            String::from("map"),
            sqlite_url,
            String::from("--format"),
            String::from("agent"),
        ],
        vec![
            String::from("lite"),
            String::from("tables"),
            db_text,
            String::from("--format"),
            String::from("agent"),
        ],
        vec![
            String::from("audit"),
            String::from("check"),
            String::from("--sql"),
            String::from("SELECT customer_id, revenue FROM orders WHERE revenue >= 0"),
            String::from("--format"),
            String::from("agent"),
        ],
        vec![
            String::from("sql"),
            String::from("check"),
            query.display().to_string(),
            String::from("--format"),
            String::from("agent"),
        ],
        vec![
            String::from("data"),
            String::from("check"),
            contract.display().to_string(),
            events.display().to_string(),
            String::from("--format"),
            String::from("agent"),
        ],
        vec![
            String::from("fea"),
            String::from("validate"),
            spec.display().to_string(),
            String::from("--format"),
            String::from("agent"),
        ],
        vec![
            String::from("drift"),
            String::from("snapshot"),
            ml.display().to_string(),
            String::from("--out"),
            baseline.display().to_string(),
            String::from("--score-col"),
            String::from("churn_score"),
            String::from("--label-col"),
            String::from("churned"),
            String::from("--format"),
            String::from("agent"),
        ],
        vec![
            String::from("eval"),
            String::from("binary"),
            predictions.display().to_string(),
            String::from("--y"),
            String::from("churned"),
            String::from("--p"),
            String::from("churn_probability"),
            String::from("--format"),
            String::from("agent"),
        ],
        vec![
            String::from("text"),
            String::from("train"),
            tickets.display().to_string(),
            String::from("--text"),
            String::from("ticket_text"),
            String::from("--label"),
            String::from("category"),
            String::from("--out"),
            text_model.display().to_string(),
            String::from("--format"),
            String::from("agent"),
        ],
        vec![
            String::from("score"),
            String::from("inspect"),
            model.display().to_string(),
            String::from("--format"),
            String::from("agent"),
        ],
        vec![
            String::from("run"),
            String::from("plan"),
            pipeline.display().to_string(),
            String::from("--format"),
            String::from("agent"),
        ],
    ];
    for args in cases {
        run_agent_json(&args)?;
    }
    Ok(())
}

#[test]
fn describe_exposes_live_schema_and_markdown_table() -> Result<(), Box<dyn std::error::Error>> {
    let root = run_agent_json(&[
        String::from("describe"),
        String::from("--format"),
        String::from("agent"),
    ])?;
    let verbs = root["core_engines"]
        .as_array()
        .expect("core engines array")
        .iter()
        .filter_map(|engine| engine["name"].as_str())
        .collect::<Vec<_>>();
    for verb in [
        "data", "sql", "load", "fetch", "run", "stat", "map", "pg", "lite", "mask", "sheet",
        "audit", "score", "drift", "eval", "text", "fea",
    ] {
        assert!(verbs.contains(&verb), "missing verb {verb}");
    }
    assert!(
        root["commands"]
            .as_array()
            .expect("commands array")
            .iter()
            .any(|command| command["name"] == "pack")
    );

    let fetch = run_agent_json(&[
        String::from("describe"),
        String::from("fetch"),
        String::from("--format"),
        String::from("agent"),
    ])?;
    let fetch_commands = fetch["subcommands"]
        .as_array()
        .expect("fetch subcommands")
        .iter()
        .filter_map(|command| command["name"].as_str())
        .collect::<Vec<_>>();
    for expected in ["run", "get", "state"] {
        assert!(fetch_commands.contains(&expected));
    }
    let load = run_agent_json(&[
        String::from("describe"),
        String::from("load"),
        String::from("--format"),
        String::from("agent"),
    ])?;
    let load_commands = load["subcommands"]
        .as_array()
        .expect("load subcommands")
        .iter()
        .filter_map(|command| command["name"].as_str())
        .collect::<Vec<_>>();
    for expected in ["load", "flatten"] {
        assert!(load_commands.contains(&expected));
    }

    let output = keel()?
        .args(["describe", "--format", "md"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let markdown = String::from_utf8(output).expect("utf8 markdown");
    assert!(markdown.contains("| verb | legacy shim | role | subcommands |"));
    assert!(markdown.contains("| `fetch` | `fetchkeel` |"));
    assert!(markdown.contains("run, get, state"));
    assert!(markdown.contains("load, flatten"));
    Ok(())
}

#[test]
fn fields_and_max_tokens_projection_middleware_works() -> Result<(), Box<dyn std::error::Error>> {
    let projected = run_agent_json(&[
        String::from("describe"),
        String::from("--format"),
        String::from("agent"),
        String::from("--fields"),
        String::from("name,version"),
    ])?;
    assert_eq!(projected["name"], "keel");
    assert_eq!(projected["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(projected.as_object().expect("object").len(), 2);

    let dir = TempDir::new().expect("tempdir");
    let db = dir.path().join("commerce.db");
    make_sqlite(&db)?;
    let output = keel()?
        .args([
            String::from("map"),
            String::from("map"),
            format!("sqlite://{}", db.display()),
            String::from("--format"),
            String::from("agent"),
            String::from("--fields"),
            String::from("tables"),
            String::from("--max-tokens"),
            String::from("30"),
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    assert_zero_ansi(&output);
    let value: Value = serde_json::from_slice(&output).expect("valid projected JSON");
    assert!(value.get("tables").is_some() || value.get("_truncated").is_some());
    let serialized = serde_json::to_string(&value).expect("serialize projection");
    assert!(
        serialized.len().div_ceil(4) <= 30,
        "projection exceeded budget: {serialized}"
    );
    Ok(())
}

#[test]
fn argv0_shims_dispatch_status_and_uninstall() -> Result<(), Box<dyn std::error::Error>> {
    let dir = TempDir::new().expect("tempdir");
    let dir_arg = dir.path().display().to_string();
    let install = keel()?
        .args(["shims", "install", "--dir", &dir_arg, "--format", "agent"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let install_json: Value = serde_json::from_slice(&install).expect("install JSON");
    assert_eq!(install_json["ok"], true);
    assert!(dir.path().join("statkeel").is_symlink());
    assert!(dir.path().join("auditkeel").is_symlink());

    let output = Command::new(dir.path().join("statkeel"))
        .args(["skill"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    assert!(
        String::from_utf8(output)
            .expect("skill text")
            .contains("name: statkeel")
    );
    Command::new(dir.path().join("auditkeel"))
        .args(["skill"])
        .assert()
        .success();
    Command::new(dir.path().join("dapkeel"))
        .args(["skill"])
        .assert()
        .success();

    let status = keel()?
        .args(["shims", "status", "--dir", &dir_arg, "--format", "agent"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let status_json: Value = serde_json::from_slice(&status).expect("status JSON");
    assert!(
        status_json["shims"]
            .as_array()
            .expect("shims array")
            .iter()
            .any(|shim| {
                shim["name"] == "statkeel" && shim["installed"] == true && shim["ok"] == true
            })
    );

    keel()?
        .args(["shims", "uninstall", "--dir", &dir_arg, "--format", "agent"])
        .assert()
        .success();
    assert!(!dir.path().join("statkeel").exists());
    assert!(!dir.path().join("auditkeel").exists());
    Ok(())
}

#[test]
fn keel_skill_installs_once_without_doubling() -> Result<(), Box<dyn std::error::Error>> {
    let dir = TempDir::new().expect("tempdir");
    for target in [dir.path().to_path_buf(), dir.path().join("keel")] {
        keel()?
            .args(["skill", "--install", target.to_str().expect("utf8 path")])
            .assert()
            .success();
    }
    let installed = dir.path().join("keel").join("SKILL.md");
    assert!(installed.exists());
    assert!(
        !dir.path()
            .join("keel")
            .join("keel")
            .join("SKILL.md")
            .exists()
    );
    assert!(
        fs::read_to_string(installed)
            .expect("read skill")
            .contains("keel describe")
    );
    Ok(())
}

#[test]
fn doctor_agent_output_is_valid_json() -> Result<(), Box<dyn std::error::Error>> {
    let payload = run_agent_json(&[
        String::from("doctor"),
        String::from("--format"),
        String::from("agent"),
    ])?;
    assert_eq!(payload["ok"], true);
    assert_eq!(payload["core_engines"], 17);
    assert!(
        payload["binary"]
            .as_str()
            .expect("binary path")
            .ends_with("keel")
    );
    keel()?
        .args(["doctor", "--format"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("missing value for --format"));
    Ok(())
}
