"""Tests for Rust (.rs) language support: lexer, outline, find, trace, sql, check, docs, doctor."""
from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from code_map.core.engine import CodeMapEngine
from code_map.parsers.rust_lang import RustSource

REPO_ROOT = Path(__file__).resolve().parents[1]


def _run_cli(root: Path, *args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, "-m", "code_map", "--root", str(root), *args],
        cwd=str(REPO_ROOT),
        env={"PYTHONPATH": str(REPO_ROOT / "src")},
        capture_output=True,
        text=True,
        check=False,
    )


class RustLexerTests(unittest.TestCase):
    def test_lifetimes_vs_char_literals(self) -> None:
        src = (
            "pub fn pick<'a, 'static>(a: &'a str, ch: char) -> &'a str {\n"
            "    let _c = '\\n';\n"
            "    let _x = 'z';\n"
            "    a\n"
            "}\n"
        )
        rs = RustSource(src)
        decls = [(d.kind, d.name) for d in rs.declarations()]
        self.assertEqual(decls, [("fn", "pick")])
        texts = [t.text for t in rs.tokens]
        self.assertIn("'a", texts)
        self.assertIn("'\\n'", texts)
        self.assertIn("'z'", texts)

    def test_nested_block_comments_and_raw_strings_and_raw_ident(self) -> None:
        src = (
            "/* outer /* inner */ still comment\n"
            "   fn fake_commented() {}\n"
            "*/\n"
            "pub fn real_fn() {\n"
            '    let r#type = r#"SELECT * FROM "users" WHERE id = 1"#;\n'
            '    let _b = br#"raw bytes"#;\n'
            '    let _s = "hello\\nworld";\n'
            "    foo::<Vec<String>>(r#type);\n"
            "}\n"
        )
        rs = RustSource(src)
        decls = [(d.kind, d.name) for d in rs.declarations()]
        self.assertEqual(decls, [("fn", "real_fn")])
        strings = [t.string() for t in rs.tokens if t.string() is not None]
        self.assertIn('SELECT * FROM "users" WHERE id = 1', strings)
        self.assertIn("raw bytes", strings)
        self.assertIn("hello\nworld", strings)
        self.assertIn("r#type", [t.text for t in rs.tokens])

    def test_uses_expansion(self) -> None:
        src = (
            "use std::collections::{HashMap, HashSet as Set};\n"
            "use crate::models::{self, User};\n"
            "pub fn iter_demo<'a>() -> impl Iterator<Item = &'a str> + use<'a> {\n"
            "    let _x = 1;\n"
            "    std::iter::empty()\n"
            "}\n"
        )
        rs = RustSource(src)
        uses = [(u.path, u.alias) for u in rs.uses()]
        self.assertEqual(
            sorted(uses),
            sorted([
                ("std::collections::HashMap", "HashMap"),
                ("std::collections::HashSet", "Set"),
                ("crate::models", "models"),
                ("crate::models::User", "User"),
            ]),
        )

    def test_const_and_qualified_impl_declarations(self) -> None:
        src = (
            "pub const MAX_ITEMS: usize = 10;\n"
            "pub const fn helper() -> usize { MAX_ITEMS }\n"
            "impl crate::models::User {\n"
            "    pub fn id(&self) -> usize { 0 }\n"
            "}\n"
        )
        rs = RustSource(src)
        decls = list(rs.declarations())
        summary = [(d.kind, d.name) for d in decls]
        self.assertIn(("const", "MAX_ITEMS"), summary)
        self.assertIn(("fn", "helper"), summary)
        impl_decl = next(d for d in decls if d.kind == "impl")
        self.assertEqual(impl_decl.name, "User")
        self.assertEqual(rs.text(impl_decl.name_index), "User")


class RustEndToEndTests(unittest.TestCase):
    def _build_fixture(self) -> Path:
        td = tempfile.TemporaryDirectory()
        self.addCleanup(td.cleanup)
        root = Path(td.name)
        (root / "Cargo.toml").write_text('[package]\nname = "demo"\nversion = "0.1.0"\n', encoding="utf-8")
        (root / ".env.example").write_text("DATABASE_URL=postgres://localhost/demo\nAPI_KEY=secret\n", encoding="utf-8")
        (root / "src").mkdir()
        (root / "tests").mkdir()
        (root / "web").mkdir()

        (root / "src" / "db.rs").write_text(
            "/// Load a user row by id.\n"
            "pub fn load_user(id: i64) -> String {\n"
            '    let _q = r#"SELECT id, name FROM users WHERE id = $1"#;\n'
            '    let _url = std::env::var("DATABASE_URL").unwrap_or_default();\n'
            '    let _k = env!("API_KEY");\n'
            "    format_row(id)\n"
            "}\n\n"
            "fn format_row(id: i64) -> String {\n"
            '    format!("{id}")\n'
            "}\n",
            encoding="utf-8",
        )
        (root / "src" / "models.rs").write_text(
            "pub struct User {\n"
            "    pub id: i64,\n"
            "}\n\n"
            "pub trait Renderable {\n"
            "    fn render(&self) -> String;\n"
            "}\n\n"
            "impl Renderable for User {\n"
            "    fn render(&self) -> String {\n"
            '        String::from("ok")\n'
            "    }\n"
            "}\n\n"
            "impl User {\n"
            "    pub fn new(id: i64) -> Self {\n"
            "        Self { id }\n"
            "    }\n"
            "}\n\n"
            "pub enum Status {\n"
            "    Active,\n"
            "}\n",
            encoding="utf-8",
        )
        (root / "src" / "main.rs").write_text(
            "use axum::{routing::get, Router};\n"
            "use crate::db::load_user;\n\n"
            "/// Fetch a single user.\n"
            "#[allow(dead_code)]\n"
            "pub async fn get_user() -> String {\n"
            "    load_user(1)\n"
            "}\n\n"
            "pub async fn create_user() -> &'static str {\n"
            '    "created"\n'
            "}\n\n"
            "pub fn build_app() -> Router {\n"
            '    let api = Router::new().route("/users", get(get_user).post(create_user));\n'
            '    Router::new().nest("/api", api)\n'
            "}\n",
            encoding="utf-8",
        )
        (root / "tests" / "api_test.rs").write_text(
            "#[test]\n"
            "fn smoke_get_user() {\n"
            "    let _ = 1;\n"
            "}\n",
            encoding="utf-8",
        )
        (root / "web" / "app.js").write_text(
            'fetch("/api/users");\n',
            encoding="utf-8",
        )
        (root / "README.md").write_text(
            "# Demo\n\nSee `src/db.rs` and `load_user`.\n",
            encoding="utf-8",
        )
        return root

    def test_outline_file_and_dir(self) -> None:
        root = self._build_fixture()
        engine = CodeMapEngine(root)

        models_out = engine.outline("src/models.rs")
        items = [(i["kind"], i["name"]) for i in models_out["items"]]
        self.assertIn(("struct", "User"), items)
        self.assertIn(("trait", "Renderable"), items)
        self.assertIn(("method", "Renderable::render"), items)
        self.assertIn(("impl", "Renderable for User"), items)
        self.assertIn(("method", "User::render"), items)
        self.assertIn(("impl", "User"), items)
        self.assertIn(("method", "User::new"), items)
        self.assertIn(("enum", "Status"), items)

        docs_out = engine.outline("src/main.rs", detail="docs")
        get_user = next(i for i in docs_out["items"] if i["name"] == "get_user")
        self.assertEqual(get_user["doc"], "Fetch a single user.")

        dir_out = engine.outline("src")
        files = [f["file"] for f in dir_out["files"]]
        self.assertEqual(files, ["src/db.rs", "src/main.rs", "src/models.rs"])

    def test_find_symbols_exact_kind_and_path(self) -> None:
        root = self._build_fixture()
        res = _run_cli(root, "--find", "load_user", "--json")
        self.assertEqual(res.returncode, 0, res.stderr)
        data = json.loads(res.stdout)
        rs = data["rust"]
        self.assertTrue(any(d["name"] == "load_user" and d["file"] == "src/db.rs" for d in rs["definitions"]))
        self.assertTrue(any(c["name"] == "load_user" and c["file"] == "src/main.rs" for c in rs["calls"]))
        self.assertTrue(any(i["name"] == "crate::db::load_user" for i in rs["imports"]))

        def_only = _run_cli(root, "--find", "load_user", "--exact", "--kind", "definition", "--json")
        self.assertEqual(def_only.returncode, 0, def_only.stderr)
        def_data = json.loads(def_only.stdout)
        self.assertEqual(len(def_data["rust"]["definitions"]), 1)
        self.assertNotIn("calls", def_data["rust"])

        scoped = _run_cli(root, "--find", "load_user", "--path", "src/main.rs", "--json")
        self.assertEqual(scoped.returncode, 0, scoped.stderr)
        scoped_data = json.loads(scoped.stdout)
        self.assertEqual(scoped_data["rust"].get("definitions", []), [])
        self.assertEqual(len(scoped_data["rust"]["calls"]), 1)

    def test_trace_cross_file_and_route(self) -> None:
        root = self._build_fixture()
        res = _run_cli(root, "--trace", "load_user", "--direction", "both", "--depth", "2", "--json")
        self.assertEqual(res.returncode, 0, res.stderr)
        data = json.loads(res.stdout)
        down_labels = [c["label"] for c in data["chains"][0]["children"]]
        up_labels = [c["label"] for c in data["upstream_chains"][0]["children"]]
        self.assertIn("format_row", down_labels)
        self.assertIn("get_user", up_labels)

    def test_sql_extraction(self) -> None:
        root = self._build_fixture()
        res = _run_cli(root, "--sql", "--json")
        self.assertEqual(res.returncode, 0, res.stderr)
        data = json.loads(res.stdout)
        self.assertEqual(data["by_lang"].get("rust"), 1)
        self.assertTrue(any("SELECT id, name FROM users" in it["sql"] for it in data["items"]))

    def test_check_axum_and_env_and_docs_and_doctor(self) -> None:
        root = self._build_fixture()
        chk = _run_cli(root, "--check", "--json")
        self.assertEqual(chk.returncode, 0, chk.stderr)
        chk_data = json.loads(chk.stdout)
        self.assertEqual(chk_data.get("unmapped_fetches", []), [])
        self.assertEqual(chk_data.get("method_mismatches", []), [])
        self.assertEqual(chk_data.get("diagnostics", []), [])
        self.assertGreaterEqual(chk_data["coverage"]["route_paths"], 1)

        docs = _run_cli(root, "--check-docs", "--json")
        self.assertEqual(docs.returncode, 0, docs.stderr)

        doc = _run_cli(root, "--doctor", "--json")
        self.assertEqual(doc.returncode, 0, doc.stderr)
        doc_data = json.loads(doc.stdout)
        self.assertEqual(doc_data["files"]["rust"], 3)
        self.assertIn("rust_web", doc_data["detected_frameworks"])

    def test_actix_and_rocket_routes(self) -> None:
        td = tempfile.TemporaryDirectory()
        self.addCleanup(td.cleanup)
        root = Path(td.name)
        (root / "src").mkdir()
        (root / "web").mkdir()
        (root / "src" / "actix.rs").write_text(
            "use actix_web::{get, post, web, HttpResponse};\n\n"
            '#[get("/items")]\n'
            "async fn list_items() -> HttpResponse { HttpResponse::Ok().finish() }\n\n"
            "pub fn config(cfg: &mut web::ServiceConfig) {\n"
            '    cfg.service(web::scope("/v1").service(list_items));\n'
            "}\n",
            encoding="utf-8",
        )
        (root / "src" / "rocket_app.rs").write_text(
            "use rocket::{get, routes};\n\n"
            '#[get("/widgets/<id>")]\n'
            "fn get_widget(id: u32) -> &'static str { \"ok\" }\n\n"
            "fn rocket() {\n"
            '    rocket::build().mount("/api", routes![get_widget]);\n'
            "}\n",
            encoding="utf-8",
        )
        (root / "web" / "app.js").write_text(
            'fetch("/v1/items");\nfetch("/api/widgets/42");\n',
            encoding="utf-8",
        )
        chk = _run_cli(root, "--check", "--json")
        self.assertEqual(chk.returncode, 0, chk.stderr)
        data = json.loads(chk.stdout)
        self.assertEqual(data.get("unmapped_fetches", []), [])
        self.assertEqual(data.get("method_mismatches", []), [])
        self.assertEqual(data.get("diagnostics", []), [])
        self.assertEqual(data["coverage"]["route_paths"], 2)

    def test_non_web_crate_and_method_call_isolation(self) -> None:
        td = tempfile.TemporaryDirectory()
        self.addCleanup(td.cleanup)
        root = Path(td.name)
        (root / "src").mkdir()
        (root / "src" / "other.rs").write_text(
            "pub struct Bag;\n"
            "impl Bag {\n"
            "    pub fn collect(&self) -> usize { 0 }\n"
            "}\n",
            encoding="utf-8",
        )
        (root / "src" / "lib.rs").write_text(
            "pub const LIMIT: usize = 5;\n"
            "pub fn build_list() -> Vec<i32> {\n"
            "    (0..3).collect()\n"
            "}\n",
            encoding="utf-8",
        )
        doc = _run_cli(root, "--doctor", "--json")
        self.assertEqual(doc.returncode, 0, doc.stderr)
        doc_data = json.loads(doc.stdout)
        self.assertEqual(doc_data["files"]["rust"], 2)
        self.assertNotIn("rust_web", doc_data.get("detected_frameworks", []))

        tr = _run_cli(root, "--trace", "build_list", "--direction", "downstream", "--depth", "2", "--json")
        self.assertEqual(tr.returncode, 0, tr.stderr)
        tr_data = json.loads(tr.stdout)
        down = [c["label"] for c in tr_data["chains"][0].get("children", [])]
        self.assertNotIn("Bag::collect", down)

        out = CodeMapEngine(root).outline("src/lib.rs")
        self.assertIn(("const", "LIMIT"), [(i["kind"], i["name"]) for i in out["items"]])


if __name__ == "__main__":
    unittest.main()
