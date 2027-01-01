//! Symbol references (`file#/path`) end to end: how a reference spells a path, and that every file
//! type with symbols is wired to a parser that derives them. The tests observe resolution through
//! `same-as`, since a block agrees with its target only when the reference resolved to the right
//! value.
//!
//! Each file type gets one minimal test. What a language derives is pinned by its own unit tests,
//! which call its parser directly and so cannot tell whether an extension reaches that parser.

use assert_cmd::assert::OutputAssertExt;
use common::cargo_bin_cmd;

mod common;

#[test]
fn symbol_paths_with_escapes_resolve() {
    // Each block in the fixture spells its path with a different escape.
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/escapes_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn symbol_path_with_a_filter_resolves() {
    // The filter picks the second item, so a path that reached the first one would fail.
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/filter_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn reference_list_mixing_symbols_and_blocks_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/mixed_list_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn c_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/c_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn cpp_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/cpp_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn h_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/h_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn go_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/go_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn go_mod_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/go_mod_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn py_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/py_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn bzl_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/bzl_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn rs_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/rs_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn ts_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/ts_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn tsx_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/tsx_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn js_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/js_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn java_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/java_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn cs_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/cs_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn kt_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/kt_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn kts_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/kts_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn swift_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/swift_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn prisma_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/prisma_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn proto_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/proto_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn graphql_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/graphql_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn graphqls_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/graphqls_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn gql_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/gql_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn tf_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/tf_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn tofu_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/tofu_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn nomad_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/nomad_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn tfvars_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/tfvars_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn hcl_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/hcl_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn xml_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/xml_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn csproj_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/csproj_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn css_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/css_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn php_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/php_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn phtml_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/phtml_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn rb_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/rb_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn sql_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/sql_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn sh_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/sh_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn dart_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/dart_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn makefile_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/makefile_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn json_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/json_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn jsonc_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/jsonc_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn toml_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/toml_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn yaml_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/yaml_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn multi_document_yaml_target_resolves() {
    // Resolves indexed paths and root-level nested compound filters against a multi-document YAML
    // manifest.
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/multi_doc_yaml_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn yml_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/yml_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn md_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/md_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn markdown_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/markdown_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn mdx_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/mdx_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn dockerfile_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/dockerfile_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn dotenv_target_resolves() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/dotenv_source.rs");
    cmd.output().unwrap().assert().success();
}

#[test]
fn dotenv_example_block_and_target_resolve() {
    let mut cmd = cargo_bin_cmd!();
    cmd.arg("tests/testdata/symbol_references/.env.example");
    cmd.output().unwrap().assert().success();
}
