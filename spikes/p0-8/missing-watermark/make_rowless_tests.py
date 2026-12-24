#!/usr/bin/env python3
"""usage: make_rowless_tests.py <tree>

Rewrites the engine test tree of <tree> (test files only) so that no fixture
creates a watermark row through bump_watermark, fixtures expect level 0, and the
temporary databases are kept for scanning."""
import pathlib, re, sys

root = pathlib.Path(sys.argv[1]) / "crates/evo-engine/tests"
TRAIT='''
#[allow(dead_code, async_fn_in_trait)]
trait ProbeSkipBump {
    async fn probe_skip_bump<D: ?Sized>(
        &mut self,
        ctx: &evo_core::Context,
        reason: &D,
    ) -> evo_core::Result<i64>;
}
impl ProbeSkipBump for evo_storage::Session {
    async fn probe_skip_bump<D: ?Sized>(
        &mut self,
        _ctx: &evo_core::Context,
        _reason: &D,
    ) -> evo_core::Result<i64> {
        Ok(0)
    }
}
'''
for path in root.rglob("*.rs"):
    text = original = path.read_text()
    if ".bump_watermark(" in text:
        text = text.replace(".bump_watermark(", ".probe_skip_bump(")
        # Nested test modules need the trait in scope.
        text = re.sub(
            r"(?ms)^(mod \w+ \{\n)(.*?^\})",
            lambda m: m[1]
            + ("    #[allow(unused_imports)]\n    use super::ProbeSkipBump;\n"
               if ".probe_skip_bump(" in m[2] else "")
            + m[2],
            text,
        ) + TRAIT
    text = re.sub(r'(revoke_watermark|source_watermark)(\\?"?): ?1\b', r"\1\2: 0", text)
    text = text.replace(
        "tempfile::tempdir()", "tempfile::Builder::new().disable_cleanup(true).tempdir()"
    )
    text = text.replace(
        "tempfile::Builder::new()\n", "tempfile::Builder::new()\n.disable_cleanup(true)\n"
    )
    if text != original:
        path.write_text(text)
