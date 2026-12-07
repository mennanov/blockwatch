use assert_cmd::assert::OutputAssertExt;
use common::cargo_bin_cmd;
use predicates::prelude::predicate;

mod common;

#[test]
fn source_only_diff_resolves_untouched_target_and_passes() {
    // The diff touches only the source; the target file is not in the diff, forcing the validator
    // to read and parse it from disk.
    let diff = r#"
diff --git a/tests/testdata/same_as/source.rs b/tests/testdata/same_as/source.rs
index 1111111..2222222 100644
--- a/tests/testdata/same_as/source.rs
+++ b/tests/testdata/same_as/source.rs
@@ -1,3 +1,3 @@
 // <block same-as="tests/testdata/same_as/target.md:port">
-const PORT: u16 = 8000;
+const PORT: u16 = 8080;
 // </block>"#;
    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed"]);
    cmd.write_stdin(diff).output().unwrap().assert().success();
}

#[test]
fn diff_touching_only_one_sibling_block_resolves_the_unmodified_one() {
    // The diff modifies only the first block; the sibling target block in the same file is not in
    // the diff. The target must still be resolved (both values agree), not reported as missing.
    let diff = r#"
diff --git a/tests/testdata/same_as/sibling.rs b/tests/testdata/same_as/sibling.rs
index 1111111..2222222 100644
--- a/tests/testdata/same_as/sibling.rs
+++ b/tests/testdata/same_as/sibling.rs
@@ -1,3 +1,3 @@
 // <block same-as=":b">
-const A: u16 = 8000;
+const A: u16 = 8080;
 // </block>"#;
    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed"]);
    cmd.write_stdin(diff).output().unwrap().assert().success();
}

#[test]
fn custom_extension_mapping_applies_to_a_target_read_from_disk() {
    // The target file is outside the diff, so it is parsed from the disk rather than taken from the
    // validation context. That read has to honor `-E` too, or an extension the mapping made
    // parseable looks unsupported to `same-as` alone.
    let diff = r#"
diff --git a/tests/testdata/same_as/custom_ext_source.javascript b/tests/testdata/same_as/custom_ext_source.javascript
index 1111111..2222222 100644
--- a/tests/testdata/same_as/custom_ext_source.javascript
+++ b/tests/testdata/same_as/custom_ext_source.javascript
@@ -1,3 +1,3 @@
 // <block same-as="tests/testdata/same_as/custom_ext_target.javascript:port">
-const PORT = 8000;
+const PORT = 8080;
 // </block>"#;
    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed", "-E", "javascript=js"]);
    cmd.write_stdin(diff).output().unwrap().assert().success();
}

#[test]
fn whole_file_target_agreeing_with_the_block_passes() {
    // The block's own `same-as-pattern` selects what to compare on each side.
    let diff = r#"
diff --git a/tests/testdata/same_as/whole_file_source.rs b/tests/testdata/same_as/whole_file_source.rs
index 1111111..2222222 100644
--- a/tests/testdata/same_as/whole_file_source.rs
+++ b/tests/testdata/same_as/whole_file_source.rs
@@ -1,3 +1,3 @@
 // <block same-as="tests/testdata/same_as/whole_file_target.json" same-as-pattern="\d{4}">
-const PORT: u16 = 8000;
+const PORT: u16 = 8080;
 // </block>"#;
    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed"]);
    cmd.write_stdin(diff).output().unwrap().assert().success();
}

#[test]
fn whole_file_target_disagreeing_with_the_block_fails() {
    let diff = r#"
diff --git a/tests/testdata/same_as/whole_file_mismatch_source.rs b/tests/testdata/same_as/whole_file_mismatch_source.rs
index 1111111..2222222 100644
--- a/tests/testdata/same_as/whole_file_mismatch_source.rs
+++ b/tests/testdata/same_as/whole_file_mismatch_source.rs
@@ -1,3 +1,3 @@
 // <block same-as="tests/testdata/same_as/whole_file_target.json" same-as-pattern="\d{4}">
-const PORT: u16 = 8080;
+const PORT: u16 = 9000;
 // </block>"#;
    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed"]);
    cmd.write_stdin(diff)
        .output()
        .unwrap()
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            r#"disagrees with tests/testdata/same_as/whole_file_target.json: missing: [\"8080\"]; missing from target: [\"9000\"]"#,
        ));
}

#[test]
fn paths_target_with_an_unlisted_directory_fails() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/same_as/paths_source.md");
    cmd.output()
        .unwrap()
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "disagrees with paths matching tests/testdata/same_as/paths/*/",
        ));
}

#[test]
fn mode_without_same_as_in_a_target_file_fails() -> anyhow::Result<()> {
    // The run reads `b.py` only to find the target. The repository is made here because the error
    // stops the run, and a fixture in `tests/testdata` would stop every test that runs on the whole
    // tree.
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("repo");
    std::fs::create_dir_all(root.join(".git"))?;
    std::fs::write(
        root.join("a.py"),
        r#"# <block same-as="b.py:colors">
red
# </block>
"#,
    )?;
    std::fs::write(
        root.join("b.py"),
        r#"# <block name="colors" same-as-mode="sequence">
red
# </block>
"#,
    )?;

    let mut cmd = cargo_bin_cmd!();
    cmd.current_dir(&root);
    cmd.arg("a.py");
    cmd.output()?
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "block colors at line 1 contains `same-as-mode` without `same-as` or `same-as-paths`",
        ));
    Ok(())
}

#[test]
fn block_with_same_as_and_same_as_paths_fails_for_each_target() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/same_as/paths_and_block_source.md");
    cmd.output()
        .unwrap()
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "disagrees with tests/testdata/same_as/paths_and_block_source.md:names",
        ))
        .stderr(predicate::str::contains(
            "disagrees with paths matching tests/testdata/same_as/paths/*/",
        ));
}

#[test]
fn symbol_targets_agreeing_with_the_blocks_pass() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/same_as/symbol_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn symbol_target_disagreeing_with_the_block_fails() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/same_as/symbol_mismatch_source.rs");
    cmd.output()
        .unwrap()
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "disagrees with tests/testdata/same_as/package.json#/dependencies/inngest:",
        ));
}

#[test]
fn symbol_target_written_in_two_places_compares_both() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/same_as/split_table_source.rs");
    cmd.output().unwrap().assert().success();
}

#[expect(
    clippy::disallowed_macros,
    reason = "reads a fixture config file, so it can't use `common::cargo_bin_cmd!`"
)]
fn blockwatch_with_config(config: &str) -> assert_cmd::Command {
    let mut cmd = assert_cmd::cargo_bin_cmd!();
    cmd.args(["--config", config]);
    cmd
}

#[test]
fn same_as_symbols_glob_block_reports_only_disagreeing_locales() -> anyhow::Result<()> {
    // A glob [[block]] checks every locale catalog against en.json and reports only differing files.
    let output = blockwatch_with_config("tests/testdata/same_as/symbols/config.toml")
        .arg("tests/testdata/same_as/symbols/locales")
        .output()?;
    output.clone().assert().code(1);
    let violations: serde_json::Value = serde_json::from_slice(&output.stderr)?;
    let files: Vec<&String> = violations
        .as_object()
        .expect("JSON violation map")
        .keys()
        .collect();
    assert_eq!(files, ["tests/testdata/same_as/symbols/locales/fr.json"]);
    let message = violations["tests/testdata/same_as/symbols/locales/fr.json"][0]["message"]
        .as_str()
        .expect("violation message");
    assert!(
        message.contains(r#"missing: ["/auth/signUp/description"]"#),
        "{message}"
    );
    Ok(())
}

#[test]
fn same_as_symbols_in_comment_tag_exits_with_2() -> anyhow::Result<()> {
    // Putting same-as-symbols on a comment-tag block exits with code 2.
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    std::fs::create_dir_all(root.join(".git"))?;
    std::fs::write(
        root.join("a.py"),
        "# <block same-as=\"en.json\" same-as-symbols=\"paths\">\nx = 1\n# </block>\n",
    )?;
    std::fs::write(root.join("en.json"), "{\"x\": 1}\n")?;

    let mut cmd = cargo_bin_cmd!();
    cmd.current_dir(root).arg("a.py");
    let output = cmd.output()?;
    output.clone().assert().code(2);
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("only works on a"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

#[test]
fn same_as_symbols_with_target_pattern_exits_with_2() -> anyhow::Result<()> {
    // Combining same-as-symbols with target-pattern exits with code 2.
    let output = blockwatch_with_config("tests/testdata/same_as/symbols/target_pattern.toml")
        .arg("tests/testdata/same_as/symbols/locales")
        .output()?;
    output.clone().assert().code(2);
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("cannot be used with `target-pattern`"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

#[test]
fn same_as_symbols_with_named_block_target_exits_with_2() -> anyhow::Result<()> {
    // Targeting a named block with same-as-symbols exits with code 2.
    let output = blockwatch_with_config("tests/testdata/same_as/symbols/named_target.toml")
        .arg("tests/testdata/same_as/symbols/locales")
        .output()?;
    output.clone().assert().code(2);
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("cannot target a named block"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

#[test]
fn same_as_symbols_with_unsupported_target_file_exits_with_2() -> anyhow::Result<()> {
    // Pointing same-as-symbols at a file format without a grammar exits with code 2.
    let output = blockwatch_with_config("tests/testdata/same_as/symbols/unsupported_target.toml")
        .arg("tests/testdata/same_as/symbols/locales")
        .output()?;
    output.clone().assert().code(2);
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("failed to read symbol paths from tests/testdata/same_as/symbols/notes.txt"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

#[test]
fn explain_same_as_symbols_block_outputs_extracted_leaf_paths() -> anyhow::Result<()> {
    // `blockwatch explain` reports extracted leaf paths and their line numbers for same-as-symbols.
    let output = blockwatch_with_config("tests/testdata/same_as/symbols/explain.toml")
        .args([
            "explain",
            "tests/testdata/same_as/symbols/locales/de.json:de-keys",
        ])
        .output()?;
    output.clone().assert().success().stderr("");
    let explanation: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(explanation["checks"]["same-as"]["mode"], "set");
    assert_eq!(
        explanation["checks"]["same-as"]["records"],
        serde_json::json!([
            {
                "groups": { "value": "/auth/signUp/description" },
                "line": 4,
                "match": "/auth/signUp/description"
            },
            {
                "groups": { "value": "/auth/signIn/title" },
                "line": 7,
                "match": "/auth/signIn/title"
            }
        ])
    );
    assert_eq!(
        explanation["checks"]["same-as"]["symbol_paths"],
        serde_json::json!(["/auth/signUp/description", "/auth/signIn/title"])
    );
    assert_eq!(
        explanation["checks"]["same-as"]["targets"][0]["symbol_paths"],
        serde_json::json!(["/auth/signIn/title", "/auth/signUp/description"])
    );
    assert_eq!(
        explanation["checks"]["same-as"]["targets"][0]["reason"],
        serde_json::Value::Null
    );
    Ok(())
}

#[test]
fn same_as_symbols_cross_format_with_pattern_and_format_passes() {
    // TypeScript object keys filtered by pattern and formatted per segment match snake_case JSON keys.
    blockwatch_with_config("tests/testdata/same_as/symbols/cross_lang/ts_json.toml")
        .arg("tests/testdata/same_as/symbols/cross_lang/fr.json")
        .output()
        .unwrap()
        .assert()
        .success();
}

#[test]
fn same_as_symbols_cross_format_nesting_mismatch_fails() {
    // Formatting segments separately keeps nesting boundaries distinct across TypeScript and JSON.
    let output =
        blockwatch_with_config("tests/testdata/same_as/symbols/cross_lang/ts_json_mismatch.toml")
            .arg("tests/testdata/same_as/symbols/cross_lang/bad_fr.json")
            .output()
            .unwrap();
    output.clone().assert().code(1);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(
            r#"missing: [\"/auth/sign_in/title\", \"/auth/sign_up/title\"]; missing from target: [\"/auth/sign_in_title\"]"#
        ),
        "{stderr}"
    );
}

#[test]
fn same_as_symbols_non_json_languages_pass() {
    // Dotenv, HCL, Python, XML, and Markdown files compare leaf symbol paths across formats.
    blockwatch_with_config("tests/testdata/same_as/symbols/cross_lang/non_json_parity.toml")
        .arg("tests/testdata/same_as/symbols/cross_lang")
        .output()
        .unwrap()
        .assert()
        .success();
}
