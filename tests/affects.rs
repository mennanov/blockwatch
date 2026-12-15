use assert_cmd::assert::OutputAssertExt;
use common::cargo_bin_cmd;
use predicates::prelude::predicate;
use serde_json::json;

mod common;

#[test]
fn diff_with_unsatisfied_blocks_fails() {
    let diff_content = r#"
diff --git a/tests/testdata/affects/sibling.md b/tests/testdata/affects/sibling.md
index abc123..def456 100644
--- a/tests/testdata/affects/sibling.md
+++ b/tests/testdata/affects/sibling.md
@@ -1,6 +1,5 @@
 # Testing data for integration tests

 [//]: # (<block affects=":foo">)
-First block.

 [//]: # (</block>)
"#;

    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed"]);
    let output = cmd.write_stdin(diff_content).output().unwrap();

    output.assert()
        .failure()
        .stderr(predicate::function(|output: &str| {
            let output_json: serde_json::Value = serde_json::from_str(output).unwrap();
            let value: serde_json::Value = json!({
              "tests/testdata/affects/sibling.md": [
                {
                  "range": {
                    "start": {
                        "line": 3,
                        "character": 10
                    },
                    "end": {
                        "line": 3,
                        "character": 32
                    }
                  },
                  "code": "affects",
                  "message": "Block tests/testdata/affects/sibling.md:(unnamed) at line 3 is modified, but tests/testdata/affects/sibling.md:foo is not",
                  "severity": 1,
                  "data": {
                    "affected_block_file_path": "tests/testdata/affects/sibling.md",
                    "affected_block_name": "foo",
                  }
                }
              ]
            });
            assert_eq!(output_json, value);
            true
        }));
}

#[test]
fn diff_with_satisfied_blocks_succeeds() {
    // The diff deletes one line inside each block, so its post-image matches the on-disk fixture
    // and both blocks' contents count as modified.
    let diff_content = r#"
diff --git a/tests/testdata/affects/sibling.md b/tests/testing_data
index abc123..def456 100644
--- a/tests/testdata/affects/sibling.md
+++ b/tests/testdata/affects/sibling.md
@@ -1,13 +1,11 @@
 # Testing data for integration tests

 [//]: # (<block affects=":foo">)
-Deleted first line.
 First block.

 [//]: # (</block>)

 [//]: # (<block name="foo">)
-Deleted second line.
 Second block.

 [//]: # (</block>)
"#;

    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed"]);
    cmd.write_stdin(diff_content);

    let output = cmd.output().expect("Failed to get command output");

    output.assert().success();
}

#[test]
fn diff_with_satisfied_blocks_non_root_dir_succeeds() {
    // Same post-image-consistent diff as `diff_with_satisfied_blocks_succeeds`.
    let diff_content = r#"
diff --git a/tests/testdata/affects/sibling.md b/tests/testing_data
index abc123..def456 100644
--- a/tests/testdata/affects/sibling.md
+++ b/tests/testdata/affects/sibling.md
@@ -1,13 +1,11 @@
 # Testing data for integration tests

 [//]: # (<block affects=":foo">)
-Deleted first line.
 First block.

 [//]: # (</block>)

 [//]: # (<block name="foo">)
-Deleted second line.
 Second block.

 [//]: # (</block>)
"#;

    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed"]);
    cmd.current_dir("./tests");
    cmd.write_stdin(diff_content);

    let output = cmd.output().expect("Failed to get command output");

    output.assert().success();
}

#[test]
fn diff_with_only_tag_modified_succeeds() {
    let diff_content = r#"
diff --git a/tests/testdata/affects/sibling.md b/tests/testdata/affects/sibling.md
index abc123..def456 100644
--- a/tests/testdata/affects/sibling.md
+++ b/tests/testdata/affects/sibling.md
@@ -1,6 +1,6 @@
 # Testing data for integration tests

-[//]: # (<block affects=":foo" name="first">)
+[//]: # (<block affects=":foo">)
 First block.

 [//]: # (</block>)
"#;

    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed"]);
    cmd.write_stdin(diff_content);

    let output = cmd.output().expect("Failed to get command output");

    output.assert().success();
}

#[test]
fn diff_with_both_the_tag_and_the_content_modified_succeeds() {
    // The target's edit adds a comment above the block, changes its start tag and changes its
    // content, all in one change group. The content change is the one that satisfies `affects`, and
    // the two changes above it must not hide it.
    let diff_content = r#"
diff --git a/tests/testdata/affects/tag_and_content_source.ts b/tests/testdata/affects/tag_and_content_source.ts
index abc123..def456 100644
--- a/tests/testdata/affects/tag_and_content_source.ts
+++ b/tests/testdata/affects/tag_and_content_source.ts
@@ -1,3 +1,3 @@
 // <block name="source" affects="tests/testdata/affects/tag_and_content_target.ts:target">
-const value = 1;
+const value = 2;
 // </block>
diff --git a/tests/testdata/affects/tag_and_content_target.ts b/tests/testdata/affects/tag_and_content_target.ts
index abc123..def456 100644
--- a/tests/testdata/affects/tag_and_content_target.ts
+++ b/tests/testdata/affects/tag_and_content_target.ts
@@ -1,3 +1,4 @@
-// <block name="target" affects="tests/testdata/affects/tag_and_content_source.ts:source">
-const value = 1;
+// Added explanation.
+// <block name="target" affects="tests/testdata/affects/tag_and_content_source.ts:source" severity="warning">
+const value = 2;
 // </block>
"#;

    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed"]);
    cmd.write_stdin(diff_content);

    let output = cmd.output().expect("Failed to get command output");

    output.assert().success();
}

#[test]
fn diff_with_only_tag_modified_in_hunk_with_more_added_than_deleted_lines_succeeds() {
    let diff_content = r#"
diff --git a/tests/testdata/affects/more_added_than_deleted.py b/tests/testdata/affects/more_added_than_deleted.py
index abc123..def456 100644
--- a/tests/testdata/affects/more_added_than_deleted.py
+++ b/tests/testdata/affects/more_added_than_deleted.py
@@ -1,2 +1,3 @@
-# Project dependencies.
-# <block name="deps" affects=":deps-docs">
+# Project dependencies, kept sorted
+# and unique.
+# <block name="deps" affects=":deps-docs" keep-sorted="asc">
"#;

    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed"]);
    cmd.write_stdin(diff_content);

    let output = cmd.output().expect("Failed to get command output");

    output.assert().success();
}

#[test]
fn diff_with_only_tag_multiple_lines_modified_succeeds() {
    // Modifying a start tag over several lines does not touch the block's content, so there should
    // be no violations.
    let diff_content = r#"
diff --git a/tests/testdata/affects/multiline_tag_source.rs b/tests/testdata/affects/multiline_tag_source.rs
index abc123..def456 100644
--- a/tests/testdata/affects/multiline_tag_source.rs
+++ b/tests/testdata/affects/multiline_tag_source.rs
@@ -1,3 +1,5 @@
-// <block name="source" affects="tests/testdata/affects/multiline_tag_target.rs:target">
+/* <block name="source"
+   affects="tests/testdata/affects/multiline_tag_target.rs:target"
+   severity="error"> */
 const PORT: u16 = 8080;
 // </block>
"#;

    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed"]);
    let output = cmd.write_stdin(diff_content).output().unwrap();

    output.assert().success();
}

#[test]
fn diff_deleting_the_lines_above_a_block_succeeds() {
    // The deleted lines sat above the start tag, so the block's content is untouched and the
    // blocks it affects need no update.
    let diff_content = r#"
diff --git a/tests/testdata/affects/cross_file_source.rs b/tests/testdata/affects/cross_file_source.rs
index abc123..def456 100644
--- a/tests/testdata/affects/cross_file_source.rs
+++ b/tests/testdata/affects/cross_file_source.rs
@@ -1,5 +1,3 @@
-use std::fmt;
-
 // <block name="limits" affects="tests/testdata/affects/cross_file_target.md:limits">
 pub const MAX: usize = 20;
 // </block>
"#;

    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed"]);
    let output = cmd.write_stdin(diff_content).output().unwrap();

    output.assert().success();
}

#[test]
fn diff_dependent_block_with_only_tag_multiple_lines_modified_fails() {
    // Modifying the affected block's start tag must not satisfy the reference: the content has not
    // been updated.
    let diff_content = r#"
diff --git a/tests/testdata/affects/multiline_tag_source.rs b/tests/testdata/affects/multiline_tag_source.rs
index abc123..def456 100644
--- a/tests/testdata/affects/multiline_tag_source.rs
+++ b/tests/testdata/affects/multiline_tag_source.rs
@@ -1,5 +1,5 @@
 /* <block name="source"
    affects="tests/testdata/affects/multiline_tag_target.rs:target"
    severity="error"> */
-const PORT: u16 = 8000;
+const PORT: u16 = 8080;
 // </block>
diff --git a/tests/testdata/affects/multiline_tag_target.rs b/tests/testdata/affects/multiline_tag_target.rs
index abc123..def456 100644
--- a/tests/testdata/affects/multiline_tag_target.rs
+++ b/tests/testdata/affects/multiline_tag_target.rs
@@ -1,3 +1,5 @@
-// <block name="target" severity="error" keep-sorted>
+/* <block name="target"
+   severity="error"
+   keep-sorted> */
 const PORT: u16 = 8080;
 // </block>
"#;

    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed"]);
    let output = cmd.write_stdin(diff_content).output().unwrap();

    output.assert().failure().stderr(predicate::str::contains(
        "tests/testdata/affects/multiline_tag_target.rs:target is not",
    ));
}

#[test]
fn diff_dependent_block_with_only_tag_modified_fails() {
    let diff_content = r#"
diff --git a/tests/testdata/affects/sibling.md b/tests/testing_data
index abc123..def456 100644
--- a/tests/testdata/affects/sibling.md
+++ b/tests/testdata/affects/sibling.md
@@ -1,11 +1,10 @@
 # Testing data for integration tests

 [//]: # (<block affects=":foo">)
-First block.

 [//]: # (</block>)

- [//]: # (<block name="foo" test="value">)
+ [//]: # (<block name="foo">)
 Second block.

 [//]: # (</block>)
"#;

    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed"]);
    cmd.write_stdin(diff_content);

    let output = cmd.output().expect("Failed to get command output");

    output.assert()
        .failure()
        .stderr(predicate::function(|output: &str| {
            let output_json: serde_json::Value = serde_json::from_str(output).unwrap();
            let value: serde_json::Value = json!({
              "tests/testdata/affects/sibling.md": [
                {
                  "range": {
                    "start": {
                        "line": 3,
                        "character": 10
                    },
                    "end": {
                        "line": 3,
                        "character": 32
                    }
                  },
                  "code": "affects",
                  "message": "Block tests/testdata/affects/sibling.md:(unnamed) at line 3 is modified, but tests/testdata/affects/sibling.md:foo is not",
                  "severity": 1,
                  "data": {
                    "affected_block_file_path": "tests/testdata/affects/sibling.md",
                    "affected_block_name": "foo",
                  }
                }
              ]
            });
            assert_eq!(output_json, value);
            true
        }));
}

/// The diff that both cross-file tests below feed in. It changes the source block and its `affects`
/// target together, which is exactly what the rule asks for, so no invocation over it may fail.
const CROSS_FILE_DIFF: &str = r#"
diff --git a/tests/testdata/affects/cross_file_source.rs b/tests/testdata/affects/cross_file_source.rs
index abc123..def456 100644
--- a/tests/testdata/affects/cross_file_source.rs
+++ b/tests/testdata/affects/cross_file_source.rs
@@ -1,3 +1,3 @@
 // <block name="limits" affects="tests/testdata/affects/cross_file_target.md:limits">
-pub const MAX: usize = 10;
+pub const MAX: usize = 20;
 // </block>
diff --git a/tests/testdata/affects/cross_file_target.md b/tests/testdata/affects/cross_file_target.md
index abc123..def456 100644
--- a/tests/testdata/affects/cross_file_target.md
+++ b/tests/testdata/affects/cross_file_target.md
@@ -1,5 +1,5 @@
 [//]: # (<block name="limits">)

-Max is 10.
+Max is 20.

 [//]: # (</block>)
"#;

#[test]
fn only_changed_with_globs_excluding_a_modified_affects_target_succeeds() {
    // Globs choose what a run validates; they must not shrink the set of files `affects` resolves
    // its targets against, or narrowing a run to one language would fail every cross-language rule.
    let mut cmd = cargo_bin_cmd!();
    cmd.args([
        "--diff",
        "--only-changed",
        "tests/testdata/affects/cross_file_source.rs",
    ]);
    cmd.write_stdin(CROSS_FILE_DIFF);

    let output = cmd.output().expect("Failed to get command output");

    output.assert().success();
}

#[test]
fn diff_with_globs_excluding_a_modified_affects_target_succeeds() {
    // The same guarantee on a full-tree run, where the globs filter the walk rather than the diff.
    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "tests/testdata/affects/cross_file_source.rs"]);
    cmd.write_stdin(CROSS_FILE_DIFF);

    let output = cmd.output().expect("Failed to get command output");

    output.assert().success();
}

#[test]
fn only_changed_with_globs_excluding_an_unmodified_affects_target_fails() {
    // The counterpart of the two tests above: resolving targets outside the validated set must
    // still report the ones the diff left alone, rather than assuming any excluded target is fine.
    let diff_content = r#"
diff --git a/tests/testdata/affects/cross_file_source.rs b/tests/testdata/affects/cross_file_source.rs
index abc123..def456 100644
--- a/tests/testdata/affects/cross_file_source.rs
+++ b/tests/testdata/affects/cross_file_source.rs
@@ -1,3 +1,3 @@
 // <block name="limits" affects="tests/testdata/affects/cross_file_target.md:limits">
-pub const MAX: usize = 10;
+pub const MAX: usize = 20;
 // </block>
"#;

    let mut cmd = cargo_bin_cmd!();
    cmd.args([
        "--diff",
        "--only-changed",
        "tests/testdata/affects/cross_file_source.rs",
    ]);
    cmd.write_stdin(diff_content);

    let output = cmd.output().expect("Failed to get command output");

    output.assert().failure().stderr(predicate::str::contains(
        "tests/testdata/affects/cross_file_target.md:limits is not",
    ));
}

#[test]
fn custom_extension_mapping_applies_to_a_target_outside_the_globs() {
    // The globs keep the target file out of the validation context, so `affects` reads it from disk
    // to see whether the diff changed it. That read has to honor `-E`: without the mapping the
    // file looks unparseable and its modified block is reported as unmodified.
    let diff = r#"
diff --git a/tests/testdata/affects/custom_ext_source.javascript b/tests/testdata/affects/custom_ext_source.javascript
index 1111111..2222222 100644
--- a/tests/testdata/affects/custom_ext_source.javascript
+++ b/tests/testdata/affects/custom_ext_source.javascript
@@ -1,3 +1,3 @@
 // <block affects="tests/testdata/affects/custom_ext_target.javascript:port">
-const PORT = 8000;
+const PORT = 8080;
 // </block>
diff --git a/tests/testdata/affects/custom_ext_target.javascript b/tests/testdata/affects/custom_ext_target.javascript
index 1111111..2222222 100644
--- a/tests/testdata/affects/custom_ext_target.javascript
+++ b/tests/testdata/affects/custom_ext_target.javascript
@@ -1,3 +1,3 @@
 // <block name="port">
-const PORT = 8000;
+const PORT = 8080;
 // </block>"#;
    let mut cmd = cargo_bin_cmd!();
    cmd.args([
        "--diff",
        "--only-changed",
        "-E",
        "javascript=js",
        "tests/testdata/affects/custom_ext_source.javascript",
    ]);
    cmd.write_stdin(diff).output().unwrap().assert().success();
}

#[test]
fn full_tree_run_reports_a_dangling_affects_reference() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/affects/dangling.md");
    cmd.output()
        .unwrap()
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "references tests/testdata/affects/dangling.md:missing, which does not exist",
        ));
}

#[test]
fn diff_touching_only_the_source_of_a_whole_file_reference_fails() {
    // The target is a JSON file, which carries no blocks to reference; the whole file is the
    // target, and the diff leaves it untouched.
    let diff_content = r#"
diff --git a/tests/testdata/affects/whole_file_source.rs b/tests/testdata/affects/whole_file_source.rs
index abc123..def456 100644
--- a/tests/testdata/affects/whole_file_source.rs
+++ b/tests/testdata/affects/whole_file_source.rs
@@ -1,4 +1,4 @@
 // A source block linked to a file that carries no blocks of its own.
 // <block affects="tests/testdata/affects/whole_file_target.json">
-const PORT: u16 = 8000;
+const PORT: u16 = 8080;
 // </block>
"#;

    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed"]);
    let output = cmd.write_stdin(diff_content).output().unwrap();

    output
        .assert()
        .failure()
        .stderr(predicate::function(|output: &str| {
            let output_json: serde_json::Value = serde_json::from_str(output).unwrap();
            let violations = &output_json["tests/testdata/affects/whole_file_source.rs"];
            assert_eq!(
                violations[0]["message"],
                json!(
                    "Block tests/testdata/affects/whole_file_source.rs:(unnamed) at line 2 is \
                     modified, but tests/testdata/affects/whole_file_target.json is not"
                )
            );
            assert_eq!(
                violations[0]["data"],
                json!({
                    "affected_block_file_path": "tests/testdata/affects/whole_file_target.json"
                })
            );
            true
        }));
}

#[test]
fn diff_touching_a_whole_file_reference_target_succeeds() {
    // Any change to the target file satisfies the reference, including one that touches no block.
    let diff_content = r#"
diff --git a/tests/testdata/affects/whole_file_source.rs b/tests/testdata/affects/whole_file_source.rs
index abc123..def456 100644
--- a/tests/testdata/affects/whole_file_source.rs
+++ b/tests/testdata/affects/whole_file_source.rs
@@ -1,4 +1,4 @@
 // A source block linked to a file that carries no blocks of its own.
 // <block affects="tests/testdata/affects/whole_file_target.json">
-const PORT: u16 = 8000;
+const PORT: u16 = 8080;
 // </block>
diff --git a/tests/testdata/affects/whole_file_target.json b/tests/testdata/affects/whole_file_target.json
index abc123..def456 100644
--- a/tests/testdata/affects/whole_file_target.json
+++ b/tests/testdata/affects/whole_file_target.json
@@ -1,3 +1,3 @@
 {
-  "port": 8000
+  "port": 8080
 }
"#;

    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed"]);
    cmd.write_stdin(diff_content)
        .output()
        .unwrap()
        .assert()
        .success();
}

#[test]
fn diff_that_only_renames_a_whole_file_reference_target_fails() {
    // A rename with no content change carries no hunks, so the diff yields nothing at all for the
    // target. Moving a file must not discharge the references pointing at it: none of its content
    // changed.
    let diff_content = r#"
diff --git a/tests/testdata/affects/whole_file_source.rs b/tests/testdata/affects/whole_file_source.rs
index abc123..def456 100644
--- a/tests/testdata/affects/whole_file_source.rs
+++ b/tests/testdata/affects/whole_file_source.rs
@@ -1,4 +1,4 @@
 // A source block linked to a file that carries no blocks of its own.
 // <block affects="tests/testdata/affects/whole_file_target.json">
-const PORT: u16 = 8000;
+const PORT: u16 = 8080;
 // </block>
diff --git a/tests/testdata/affects/old_name.json b/tests/testdata/affects/whole_file_target.json
similarity index 100%
rename from tests/testdata/affects/old_name.json
rename to tests/testdata/affects/whole_file_target.json
"#;

    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed"]);
    let output = cmd.write_stdin(diff_content).output().unwrap();

    output
        .assert()
        .failure()
        .stderr(predicate::function(|output: &str| {
            let output_json: serde_json::Value = serde_json::from_str(output).unwrap();
            let violations = &output_json["tests/testdata/affects/whole_file_source.rs"];
            assert_eq!(
                violations[0]["message"],
                json!(
                    "Block tests/testdata/affects/whole_file_source.rs:(unnamed) at line 2 is \
                     modified, but tests/testdata/affects/whole_file_target.json is not"
                )
            );
            true
        }));
}

#[test]
fn diff_creating_the_whole_file_reference_target_empty_succeeds() {
    // A file the diff creates empty has a patch entry but no hunks. File creation counts as a
    // change, so the reference is satisfied.
    let diff_content = r#"
diff --git a/tests/testdata/affects/whole_file_source.rs b/tests/testdata/affects/whole_file_source.rs
index abc123..def456 100644
--- a/tests/testdata/affects/whole_file_source.rs
+++ b/tests/testdata/affects/whole_file_source.rs
@@ -1,4 +1,4 @@
 // A source block linked to a file that carries no blocks of its own.
 // <block affects="tests/testdata/affects/whole_file_target.json">
-const PORT: u16 = 8000;
+const PORT: u16 = 8080;
 // </block>
diff --git a/tests/testdata/affects/whole_file_target.json b/tests/testdata/affects/whole_file_target.json
new file mode 100644
index 0000000..e69de29
--- /dev/null
+++ b/tests/testdata/affects/whole_file_target.json
"#;

    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed"]);
    cmd.write_stdin(diff_content)
        .output()
        .unwrap()
        .assert()
        .success();
}

/// The source half of the symbol reference diffs: the block that affects `/version`, modified.
const SYMBOL_SOURCE_DIFF: &str = r#"
diff --git a/tests/testdata/affects/symbol_source.rs b/tests/testdata/affects/symbol_source.rs
index abc123..def456 100644
--- a/tests/testdata/affects/symbol_source.rs
+++ b/tests/testdata/affects/symbol_source.rs
@@ -1,3 +1,3 @@
 // <block affects="tests/testdata/affects/symbol_target.json#/version">
-const VERSION: &str = "1.0";
+const VERSION: &str = "1.1";
 // </block>
"#;

#[test]
fn diff_touching_a_symbol_reference_target_succeeds() {
    let diff_content = format!(
        "{SYMBOL_SOURCE_DIFF}{}",
        r#"diff --git a/tests/testdata/affects/symbol_target.json b/tests/testdata/affects/symbol_target.json
index abc123..def456 100644
--- a/tests/testdata/affects/symbol_target.json
+++ b/tests/testdata/affects/symbol_target.json
@@ -1,4 +1,4 @@
 {
-  "version": "1.0",
+  "version": "1.1",
   "description": "An example package"
 }
"#
    );

    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed"]);
    cmd.write_stdin(diff_content)
        .output()
        .unwrap()
        .assert()
        .success();
}

#[test]
fn diff_touching_another_symbol_in_the_target_file_fails() {
    // The target file changed, but only on the line of `/description`.
    let diff_content = format!(
        "{SYMBOL_SOURCE_DIFF}{}",
        r#"diff --git a/tests/testdata/affects/symbol_target.json b/tests/testdata/affects/symbol_target.json
index abc123..def456 100644
--- a/tests/testdata/affects/symbol_target.json
+++ b/tests/testdata/affects/symbol_target.json
@@ -1,4 +1,4 @@
 {
   "version": "1.1",
-  "description": "An old package"
+  "description": "An example package"
 }
"#
    );

    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed"]);
    cmd.write_stdin(diff_content)
        .output()
        .unwrap()
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "is modified, but tests/testdata/affects/symbol_target.json#/version is not",
        ));
}

#[test]
fn missing_symbol_in_affects_fails() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/affects/missing_symbol.rs");
    cmd.output()
        .unwrap()
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "references tests/testdata/affects/symbol_target.json#/versoin: \
             symbol not found; did you mean: /version",
        ));
}

/// The source half of the table reference diffs: the block that affects `/package`, modified.
const TABLE_SOURCE_DIFF: &str = r#"
diff --git a/tests/testdata/affects/table_source.rs b/tests/testdata/affects/table_source.rs
index abc123..def456 100644
--- a/tests/testdata/affects/table_source.rs
+++ b/tests/testdata/affects/table_source.rs
@@ -1,3 +1,3 @@
 // <block affects="tests/testdata/affects/table_target.toml#/package">
-const NAME: &str = "old";
+const NAME: &str = "example";
 // </block>
"#;

#[test]
fn diff_touching_the_second_place_a_table_is_written_succeeds() {
    // `[package.metadata.docs]` is written apart from `[package]`, but is part of it.
    let diff_content = format!(
        "{TABLE_SOURCE_DIFF}{}",
        r"diff --git a/tests/testdata/affects/table_target.toml b/tests/testdata/affects/table_target.toml
index abc123..def456 100644
--- a/tests/testdata/affects/table_target.toml
+++ b/tests/testdata/affects/table_target.toml
@@ -8,2 +8,2 @@
 [package.metadata.docs]
-all-features = false
+all-features = true
"
    );

    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed"]);
    cmd.write_stdin(diff_content)
        .output()
        .unwrap()
        .assert()
        .success();
}

#[test]
fn diff_deleting_the_last_pair_of_a_table_section_succeeds() {
    let diff_content = format!(
        "{TABLE_SOURCE_DIFF}{}",
        r#"diff --git a/tests/testdata/affects/table_target.toml b/tests/testdata/affects/table_target.toml
index abc123..def456 100644
--- a/tests/testdata/affects/table_target.toml
+++ b/tests/testdata/affects/table_target.toml
@@ -1,6 +1,5 @@
 [package]
 name = "example"
 version = "1.1"
-edition = "2021"

 [dependencies]
"#
    );

    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed"]);
    cmd.write_stdin(diff_content)
        .output()
        .unwrap()
        .assert()
        .success();
}

#[test]
fn diff_touching_another_table_than_the_referenced_one_fails() {
    // `[dependencies]` is written between the two places `[package]` is written.
    let diff_content = format!(
        "{TABLE_SOURCE_DIFF}{}",
        r#"diff --git a/tests/testdata/affects/table_target.toml b/tests/testdata/affects/table_target.toml
index abc123..def456 100644
--- a/tests/testdata/affects/table_target.toml
+++ b/tests/testdata/affects/table_target.toml
@@ -5,2 +5,2 @@
 [dependencies]
-serde = "0.9"
+serde = "1"
"#
    );

    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed"]);
    cmd.write_stdin(diff_content)
        .output()
        .unwrap()
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "is modified, but tests/testdata/affects/table_target.toml#/package is not",
        ));
}

const NESTED_MAPPING_SOURCE_DIFF: &str = r#"
diff --git a/tests/testdata/affects/nested_mapping_source.rs b/tests/testdata/affects/nested_mapping_source.rs
index abc123..def456 100644
--- a/tests/testdata/affects/nested_mapping_source.rs
+++ b/tests/testdata/affects/nested_mapping_source.rs
@@ -1,3 +1,3 @@
 // <block affects="tests/testdata/affects/nested_mapping_target.yaml#/image">
-const IMAGE: &str = "nginx:1.24";
+const IMAGE: &str = "nginx:1.25";
 // </block>
"#;

#[test]
fn diff_deleting_the_last_line_of_a_nested_mapping_succeeds() {
    let diff_content = format!(
        "{NESTED_MAPPING_SOURCE_DIFF}{}",
        r"diff --git a/tests/testdata/affects/nested_mapping_target.yaml b/tests/testdata/affects/nested_mapping_target.yaml
index abc123..def456 100644
--- a/tests/testdata/affects/nested_mapping_target.yaml
+++ b/tests/testdata/affects/nested_mapping_target.yaml
@@ -4 +3,0 @@
-  pullPolicy: Always
"
    );

    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed"]);
    cmd.write_stdin(diff_content)
        .output()
        .unwrap()
        .assert()
        .success();
}

#[test]
fn diff_touching_the_key_after_a_nested_mapping_fails() {
    let diff_content = format!(
        "{NESTED_MAPPING_SOURCE_DIFF}{}",
        r"diff --git a/tests/testdata/affects/nested_mapping_target.yaml b/tests/testdata/affects/nested_mapping_target.yaml
index abc123..def456 100644
--- a/tests/testdata/affects/nested_mapping_target.yaml
+++ b/tests/testdata/affects/nested_mapping_target.yaml
@@ -4 +4 @@
-replicas: 2
+replicas: 3
"
    );

    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed"]);
    cmd.write_stdin(diff_content)
        .output()
        .unwrap()
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "is modified, but tests/testdata/affects/nested_mapping_target.yaml#/image is not",
        ));
}

const BINARY_SOURCE_DIFF: &str = r#"
diff --git a/tests/testdata/affects/binary_source.rs b/tests/testdata/affects/binary_source.rs
index abc123..def456 100644
--- a/tests/testdata/affects/binary_source.rs
+++ b/tests/testdata/affects/binary_source.rs
@@ -1,3 +1,3 @@
 // <block affects="tests/testdata/affects/binary_target.png">
-const COLOR: &str = "blue";
+const COLOR: &str = "red";
 // </block>
"#;

#[test]
fn diff_touching_a_binary_target_succeeds() {
    let diff_content = format!(
        "{BINARY_SOURCE_DIFF}{}",
        r"diff --git a/tests/testdata/affects/binary_target.png b/tests/testdata/affects/binary_target.png
index d919ccf..fe5d88c 100644
Binary files a/tests/testdata/affects/binary_target.png and b/tests/testdata/affects/binary_target.png differ
"
    );

    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed"]);
    cmd.write_stdin(diff_content)
        .output()
        .unwrap()
        .assert()
        .success();
}

#[test]
fn diff_touching_only_the_source_of_a_binary_target_fails() {
    let mut cmd = cargo_bin_cmd!();
    cmd.args(["--diff", "--only-changed"]);
    cmd.write_stdin(BINARY_SOURCE_DIFF)
        .output()
        .unwrap()
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "is modified, but tests/testdata/affects/binary_target.png is not",
        ));
}
