//! Decision 0082 ruling 4: the `brokkr.tool-dialect/v1` row names this
//! crate's private embedded validator. The embedded path is a link to the
//! published file (#1358), which brokkr-cli's packaging test holds.

#[test]
fn the_lifecycle_row_names_the_embedded_schema() {
    let row = crate::contract_lifecycle::row("contracts/tool-dialect.v1.schema.json");
    assert_eq!(row.version, "brokkr.tool-dialect/v1");
    assert_eq!(
        row.reader,
        "schema brokkr_runtime::capabilities::dialect::TOOL_DIALECT_SCHEMA"
    );
}
