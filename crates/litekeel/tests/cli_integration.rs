use assert_cmd::Command;
use predicates::prelude::*;
use tempfile::TempDir;

fn litekeel() -> Command {
    Command::new(env!("CARGO_BIN_EXE_litekeel"))
}

#[test]
fn end_to_end_insert_flatten_alter_upsert_fts_search_extract_transform_analyze_optimize() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("seminary.db");
    let db_s = db.to_str().unwrap();

    // 1. Insert nested JSONL with --flatten + --pk
    let articles_v1 = dir.path().join("articles_v1.jsonl");
    std::fs::write(
        &articles_v1,
        "{\"id\":1,\"title\":\"Systematic Theology\",\"body\":\"Doctrine of Scripture and covenant\",\"meta\":{\"dept\":\"Theology\"}}\n\
         {\"id\":2,\"title\":\"Greek Exegesis\",\"body\":\"Koine syntax and New Testament verbs\",\"meta\":{\"dept\":\"Biblical Studies\"}}\n\
         {\"id\":3,\"title\":\"Church History\",\"body\":\"Reformation confessions and early creeds\",\"meta\":{\"dept\":\"Theology\"}}\n",
    )
    .unwrap();

    litekeel()
        .args([
            "insert",
            db_s,
            "articles",
            articles_v1.to_str().unwrap(),
            "--pk",
            "id",
            "--flatten",
            "--format",
            "json",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"rows_processed\": 3"))
        .stdout(predicate::str::contains("meta_dept"));

    // 2. Enable FTS5 with automatic triggers + porter stemmer!
    litekeel()
        .args([
            "enable-fts",
            db_s,
            "articles",
            "title",
            "body",
            "--tokenize",
            "porter",
            "--create-triggers",
            "--format",
            "json",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"rows_indexed\": 3"));

    // 3. Upsert with --alter (adds new `rating` column AND updates row 1 + inserts row 4,
    //    verifying FTS5 triggers auto-index row 4!)
    let articles_v2 = dir.path().join("articles_v2.jsonl");
    std::fs::write(
        &articles_v2,
        "{\"id\":1,\"rating\":4.9}\n\
         {\"id\":4,\"title\":\"Apologetics Primer\",\"body\":\"Presuppositional theology and worldview\",\"meta_dept\":\"Apologetics\",\"rating\":4.8}\n",
    )
    .unwrap();

    litekeel()
        .args([
            "upsert",
            db_s,
            "articles",
            articles_v2.to_str().unwrap(),
            "--pk",
            "id",
            "--alter",
            "--format",
            "json",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"rating\""));

    // 4. Search FTS5 (BM25) — must find BOTH row 1 ("Theology") and newly upserted row 4 ("theology")!
    let search_out = litekeel()
        .args(["search", db_s, "articles", "theology", "--format", "json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let search_rows: Vec<serde_json::Value> = serde_json::from_slice(&search_out).unwrap();
    assert_eq!(search_rows.len(), 2);

    // 5. Extract `meta_dept` into normalized `departments` lookup table + FK!
    litekeel()
        .args([
            "extract",
            db_s,
            "articles",
            "meta_dept",
            "--table",
            "departments",
            "--format",
            "json",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"distinct_lookup_rows\": 3"))
        .stdout(predicate::str::contains(
            "\"fk_column\": \"departments_id\"",
        ));

    // 6. Transform `departments` (rename `meta_dept` -> `name`)
    litekeel()
        .args([
            "transform",
            db_s,
            "departments",
            "--rename",
            "meta_dept:name",
            "--format",
            "json",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"rows_preserved\": 3"));

    // 7. Create index + query CSV + analyze + optimize + tables
    litekeel()
        .args([
            "create-index",
            db_s,
            "departments",
            "name",
            "--unique",
            "--if-not-exists",
        ])
        .assert()
        .success();

    litekeel()
        .args([
            "query",
            db_s,
            "SELECT a.id, a.title, d.name AS dept FROM articles a JOIN departments d ON a.departments_id = d.id ORDER BY a.id",
            "--format",
            "csv",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("1,Systematic Theology,Theology"))
        .stdout(predicate::str::contains("4,Apologetics Primer,Apologetics"));

    let out = litekeel()
        .args(["analyze", db_s, "departments", "--format", "agent"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert!(
        v.as_array()
            .unwrap()
            .iter()
            .any(|c| c["table"] == "departments" && c["column"] == "name")
    );

    litekeel()
        .args(["analyze", db_s, "departments", "--format", "md"])
        .assert()
        .success()
        .stdout(predicate::str::contains("departments.name"));

    litekeel()
        .args(["optimize", db_s, "--format", "json"])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"ok\": true"));

    let out = litekeel()
        .args(["tables", db_s, "--format", "agent"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
    let names: Vec<&str> = v
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(names.contains(&"articles"));
    assert!(names.contains(&"departments"));

    litekeel()
        .args(["tables", db_s, "--format", "md"])
        .assert()
        .success()
        .stdout(predicate::str::contains("articles"))
        .stdout(predicate::str::contains("departments"));
}

#[test]
fn insert_csv_preserves_leading_zero_ids_and_skill_works() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("ids.db");
    let csv = dir.path().join("students.csv");
    std::fs::write(&csv, "sis_id,gpa\n001001,3.92\n001002,3.45\n").unwrap();

    litekeel()
        .args([
            "insert",
            db.to_str().unwrap(),
            "students",
            csv.to_str().unwrap(),
            "--pk",
            "sis_id",
        ])
        .assert()
        .success();

    litekeel()
        .args([
            "query",
            db.to_str().unwrap(),
            "SELECT sis_id FROM students ORDER BY sis_id",
            "--format",
            "jsonl",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"sis_id\":\"001001\""));

    litekeel()
        .args(["skill"])
        .assert()
        .success()
        .stdout(predicate::str::contains("name: litekeel"));

    litekeel()
        .args(["skill", "--install", dir.path().to_str().unwrap()])
        .assert()
        .success();
    assert!(dir.path().join("litekeel/SKILL.md").exists());
}
