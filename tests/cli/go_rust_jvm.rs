use std::fs;
use std::process::Command;
use crate::common::{bin, tempfile_dir};

#[test]
fn docs_respect_excludes_and_forwarded_go_routers() {
    let tmp = tempfile_dir("docs-excludes");
    fs::create_dir_all(tmp.join("legacy")).unwrap();
    fs::write(
        tmp.join(".codemap.toml"),
        "[project]\nexclude = [\"legacy/\", \"**/generated_?.go\"]\n",
    ).unwrap();
    let source = r#"package main
import "github.com/gin-gonic/gin"
func main() {
    app := gin.New()
    attach(app)
}
func attach(r *gin.Engine) { r.GET("/api/ready", handler) }
"#;
    fs::write(tmp.join("main.go"), source).unwrap();
    fs::write(tmp.join("legacy/main.go"), source.replace("ready", "legacy")).unwrap();
    fs::write(tmp.join("generated_1.go"), source.replace("ready", "generated")).unwrap();
    fs::write(
        tmp.join("routes.md"),
        "`/api/ready`\n`/api/legacy`\n`/api/generated`\n`main.go`\n`unknownHelper()`\n",
    ).unwrap();

    let out = Command::new(bin())
        .arg("--root").arg(&tmp)
        .args(["--check-docs", "routes.md", "--json"])
        .output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let missing: Vec<_> = result["missing"].as_array().unwrap().iter()
        .map(|item| item["token"].as_str().unwrap()).collect();
    assert_eq!(missing, ["/api/legacy", "/api/generated", "unknownHelper()"]);
}


#[test]
fn parallel_go_preserves_router_factories_and_order() {
    let tmp = tempfile_dir("parallel-go");
    fs::write(tmp.join("factory.go"), r#"package main
import "github.com/gin-gonic/gin"
func NewRouter() *gin.Engine { return gin.New() }
"#).unwrap();
    fs::write(tmp.join("main.go"), r#"package main
func main() {
    r := NewRouter()
    r.GET("/api/one", handler)
}
"#).unwrap();
    let run = || {
        let out = Command::new(bin()).arg("--root").arg(&tmp)
            .args(["--find", "/api/one", "--kind", "route", "--json"])
            .output().unwrap();
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let expected = run();
    assert_eq!(expected["routes"].as_array().unwrap().len(), 1);
    for index in 0..12 {
        fs::write(tmp.join(format!("file{index}.go")), format!("package main\n// {}\n", "x".repeat(12000))).unwrap();
    }
    assert_eq!(run(), expected);
}


#[test]
fn gin_inline_group_chains_resolve_routes_on_bound_routers() {
    let root = tempfile_dir("gin-inline-group-chains");
    fs::write(
        root.join("routes.go"),
        r#"package routes
import "github.com/gin-gonic/gin"
func configure(r *gin.Engine) {
    r.Group("/api", wrap(middleware)).
        Group(`/v1`).
        GET("/items/:id", authorize, handlers.Show)
    r.Group("/api").Handle("POST", "/items", handlers.Create)
    r.GET("/api/health", handlers.Health)
    client.Group("/api").GET("/client", handlers.Show)
    r.Group(dynamicPrefix).GET("/api/dynamic", handlers.Show)
    // r.Group("/api").GET("/comment", handlers.Show)
}
"#,
    )
    .unwrap();
    let out = Command::new(bin())
        .current_dir(&root)
        .args(["--find", "/api", "--kind", "route", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let routes: std::collections::BTreeSet<_> = body["routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|route| {
            (
                route["method"].as_str().unwrap(),
                route["path"].as_str().unwrap(),
                route["line"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        routes,
        std::collections::BTreeSet::from([
            ("GET", "/api/health", 8),
            ("GET", "/api/v1/items/:id", 4),
            ("POST", "/api/items", 7),
        ]),
        "{body}"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn chi_inline_route_chains_keep_callback_and_mounted_prefixes() {
    let root = tempfile_dir("chi-inline-route-chains");
    fs::write(
        root.join("routes.go"),
        r#"package routes
import "github.com/go-chi/chi/v5"
func configure(r chi.Router) {
    r.Route("/api", func(api chi.Router) {
        api.With(auth).Group(func(group chi.Router) {
            group.Get("/inside", show)
        }).Route("/v1", func(v1 chi.Router) {
            v1.Post("/inside", create)
        }).Get("/items", show)
    }).With(auth).Get("/outside", show)
    r.With(auth).With(log).Get("/api-plain", show)
    r.Route(runtimePrefix, func(_ chi.Router) {}).Get("/api-unresolved", show)
    client.Group(nil).Get("/api-client", show)
    mounted := r.Route("/api-assigned", func(_ chi.Router) {})
    mounted.Get("/items", show)
}
"#,
    )
    .unwrap();
    let out = Command::new(bin())
        .current_dir(&root)
        .args(["--find", "/api", "--kind", "route", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let routes: std::collections::BTreeSet<_> = body["routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|route| {
            (
                route["method"].as_str().unwrap(),
                route["path"].as_str().unwrap(),
                route["line"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        routes,
        std::collections::BTreeSet::from([
            ("GET", "/api-plain", 11),
            ("GET", "/api-assigned/items", 15),
            ("GET", "/api/inside", 6),
            ("GET", "/api/outside", 4),
            ("GET", "/api/v1/items", 5),
            ("POST", "/api/v1/inside", 8),
        ]),
        "{body}"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn rust_language_support_end_to_end() {
    let tmp = tempfile_dir("rust-lang-e2e");
    fs::create_dir_all(tmp.join("src")).unwrap();
    fs::create_dir_all(tmp.join("tests")).unwrap();
    fs::create_dir_all(tmp.join("web")).unwrap();
    fs::write(tmp.join("Cargo.toml"), "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n").unwrap();
    fs::write(tmp.join(".env.example"), "DATABASE_URL=postgres://localhost/demo\nAPI_KEY=secret\n").unwrap();
    fs::write(
        tmp.join("src/db.rs"),
        "/// Load a user row by id.\n\
         pub fn load_user(id: i64) -> String {\n\
             let _q = r#\"SELECT id, name FROM users WHERE id = $1\"#;\n\
             let _url = std::env::var(\"DATABASE_URL\").unwrap_or_default();\n\
             let _k = env!(\"API_KEY\");\n\
             format_row(id)\n\
         }\n\
         fn format_row(id: i64) -> String { format!(\"{id}\") }\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/models.rs"),
        "/* outer /* inner */ fn fake_commented() {} */\n\
         pub struct User { pub id: i64 }\n\
         pub trait Renderable { fn render(&self) -> String; }\n\
         impl Renderable for User {\n\
             fn render(&self) -> String { String::from(\"ok\") }\n\
         }\n\
         impl User {\n\
             pub fn new(id: i64) -> Self { Self { id } }\n\
         }\n\
         pub enum Status { Active }\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/main.rs"),
        "use axum::{routing::get, Router};\n\
         use crate::db::load_user;\n\
         /// Fetch a single user.\n\
         #[allow(dead_code)]\n\
         pub async fn get_user<'a>() -> String {\n\
             let _c = '\\n';\n\
             load_user(1)\n\
         }\n\
         pub async fn create_user() -> &'static str { \"created\" }\n\
         pub fn build_app() -> Router {\n\
             let api = Router::new().route(\"/users\", get(get_user).post(create_user));\n\
             Router::new().nest(\"/api\", api)\n\
         }\n",
    )
    .unwrap();
    fs::write(tmp.join("tests/api_test.rs"), "#[test]\nfn smoke_get_user() { let _ = 1; }\n").unwrap();
    fs::write(tmp.join("web/app.js"), "fetch(\"/api/users\");\n").unwrap();
    fs::write(tmp.join("README.md"), "# Demo\n\nSee `src/db.rs` and `load_user`.\n").unwrap();
    let root = tmp.to_str().unwrap();

    // --outline file (structure + docs) and directory
    let out_models = Command::new(bin())
        .args(["--root", root, "--outline", "src/models.rs", "--json"])
        .output()
        .unwrap();
    assert!(out_models.status.success(), "{out_models:?}");
    let models: serde_json::Value = serde_json::from_slice(&out_models.stdout).unwrap();
    let pairs: Vec<(&str, &str)> = models["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| (i["kind"].as_str().unwrap(), i["name"].as_str().unwrap()))
        .collect();
    assert!(pairs.contains(&("struct", "User")), "{pairs:?}");
    assert!(pairs.contains(&("trait", "Renderable")), "{pairs:?}");
    assert!(pairs.contains(&("method", "Renderable::render")), "{pairs:?}");
    assert!(pairs.contains(&("impl", "Renderable for User")), "{pairs:?}");
    assert!(pairs.contains(&("method", "User::render")), "{pairs:?}");
    assert!(pairs.contains(&("method", "User::new")), "{pairs:?}");
    assert!(pairs.contains(&("enum", "Status")), "{pairs:?}");
    assert!(!pairs.iter().any(|(_, n)| *n == "fake_commented"), "{pairs:?}");

    let out_docs = Command::new(bin())
        .args(["--root", root, "--outline", "src/main.rs", "--detail", "docs", "--json"])
        .output()
        .unwrap();
    assert!(out_docs.status.success(), "{out_docs:?}");
    let docs_val: serde_json::Value = serde_json::from_slice(&out_docs.stdout).unwrap();
    let get_user = docs_val["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["name"] == "get_user")
        .unwrap();
    assert_eq!(get_user["doc"], "Fetch a single user.");

    let out_dir = Command::new(bin())
        .args(["--root", root, "--outline", "src", "--json"])
        .output()
        .unwrap();
    assert!(out_dir.status.success(), "{out_dir:?}");
    let dir_val: serde_json::Value = serde_json::from_slice(&out_dir.stdout).unwrap();
    let files: Vec<&str> = dir_val["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["file"].as_str().unwrap())
        .collect();
    assert_eq!(files, vec!["src/db.rs", "src/main.rs", "src/models.rs"]);

    // --find (definitions, calls, imports, --exact, --kind, --path)
    let out_find = Command::new(bin())
        .args(["--root", root, "--find", "load_user", "--json"])
        .output()
        .unwrap();
    assert!(out_find.status.success(), "{out_find:?}");
    let fval: serde_json::Value = serde_json::from_slice(&out_find.stdout).unwrap();
    let rs = &fval["rust"];
    assert!(rs["definitions"].as_array().unwrap().iter().any(|d| d["name"] == "load_user" && d["file"] == "src/db.rs"), "{rs}");
    assert!(rs["calls"].as_array().unwrap().iter().any(|c| c["name"] == "load_user" && c["file"] == "src/main.rs"), "{rs}");
    assert!(rs["imports"].as_array().unwrap().iter().any(|i| i["name"] == "crate::db::load_user"), "{rs}");

    let out_def = Command::new(bin())
        .args(["--root", root, "--find", "load_user", "--exact", "--kind", "definition", "--json"])
        .output()
        .unwrap();
    assert!(out_def.status.success(), "{out_def:?}");
    let dval: serde_json::Value = serde_json::from_slice(&out_def.stdout).unwrap();
    assert_eq!(dval["rust"]["definitions"].as_array().unwrap().len(), 1);
    assert!(dval["rust"].get("calls").is_none());

    let out_scoped = Command::new(bin())
        .args(["--root", root, "--find", "load_user", "--path", "src/main.rs", "--json"])
        .output()
        .unwrap();
    assert!(out_scoped.status.success(), "{out_scoped:?}");
    let sval: serde_json::Value = serde_json::from_slice(&out_scoped.stdout).unwrap();
    assert!(sval["rust"].get("definitions").is_none_or(|v| v.as_array().unwrap().is_empty()));
    assert_eq!(sval["rust"]["calls"].as_array().unwrap().len(), 1);

    // --trace
    let out_tr = Command::new(bin())
        .args(["--root", root, "--trace", "load_user", "--direction", "both", "--depth", "2", "--json"])
        .output()
        .unwrap();
    assert!(out_tr.status.success(), "{out_tr:?}");
    let tval: serde_json::Value = serde_json::from_slice(&out_tr.stdout).unwrap();
    assert_eq!(tval["chains"][0]["children"][0]["label"], "format_row", "{tval}");
    assert_eq!(tval["upstream_chains"][0]["children"][0]["label"], "get_user", "{tval}");

    // --sql
    let out_sql = Command::new(bin())
        .args(["--root", root, "--sql", "--json"])
        .output()
        .unwrap();
    assert!(out_sql.status.success(), "{out_sql:?}");
    let sql_val: serde_json::Value = serde_json::from_slice(&out_sql.stdout).unwrap();
    assert_eq!(sql_val["by_lang"]["rust"], 1, "{sql_val}");

    // --check & --doctor
    let out_chk = Command::new(bin())
        .args(["--root", root, "--check", "--json"])
        .output()
        .unwrap();
    assert!(out_chk.status.success(), "{out_chk:?}");
    let chk: serde_json::Value = serde_json::from_slice(&out_chk.stdout).unwrap();
    assert!(chk["coverage"]["route_paths"].as_u64().unwrap() >= 1, "{chk}");
    assert!(chk.get("unmapped_fetches").is_none_or(|v| v.as_array().unwrap().is_empty()), "{chk}");

    let out_doc = Command::new(bin())
        .args(["--root", root, "--doctor", "--json"])
        .output()
        .unwrap();
    assert!(out_doc.status.success(), "{out_doc:?}");
    let doc: serde_json::Value = serde_json::from_slice(&out_doc.stdout).unwrap();
    assert_eq!(doc["files"]["rust"], 3, "{doc}");
    assert!(doc["detected_frameworks"].as_array().unwrap().iter().any(|x| x == "rust_web"), "{doc}");

    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn rust_actix_and_rocket_routes() {
    let tmp = tempfile_dir("rust-actix-rocket");
    fs::create_dir_all(tmp.join("src")).unwrap();
    fs::create_dir_all(tmp.join("web")).unwrap();
    fs::write(
        tmp.join("src/actix.rs"),
        "use actix_web::{get, web, HttpResponse};\n\
         #[get(\"/items\")]\n\
         async fn list_items() -> HttpResponse { HttpResponse::Ok().finish() }\n\
         pub fn config(cfg: &mut web::ServiceConfig) {\n\
             cfg.service(web::scope(\"/v1\").service(list_items));\n\
         }\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/rocket_app.rs"),
        "use rocket::{get, routes};\n\
         #[get(\"/widgets/<id>\")]\n\
         fn get_widget(id: u32) -> &'static str { \"ok\" }\n\
         fn rocket() { rocket::build().mount(\"/api\", routes![get_widget]); }\n",
    )
    .unwrap();
    fs::write(tmp.join("web/app.js"), "fetch(\"/v1/items\");\nfetch(\"/api/widgets/42\");\n").unwrap();
    let root = tmp.to_str().unwrap();

    let out = Command::new(bin())
        .args(["--root", root, "--check", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let chk: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(chk["coverage"]["route_paths"], 2, "{chk}");
    assert!(chk.get("unmapped_fetches").is_none_or(|v| v.as_array().unwrap().is_empty()), "{chk}");

    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn rust_const_use_lifetime_non_web_and_method_isolation() {
    let tmp = tempfile_dir("rust-regressions");
    fs::create_dir_all(tmp.join("src")).unwrap();
    fs::write(
        tmp.join("src/other.rs"),
        "pub struct Bag;\nimpl Bag { pub fn collect(&self) -> usize { 0 } }\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/lib.rs"),
        "pub const MAX_ITEMS: usize = 10;\n\
         pub const fn helper() -> usize { MAX_ITEMS }\n\
         pub fn iter_demo<'a>() -> impl Iterator<Item = &'a str> + use<'a> {\n\
             let _v: Vec<i32> = (0..3).collect();\n\
             std::iter::empty()\n\
         }\n\
         impl crate::other::Bag {\n\
             pub fn size(&self) -> usize { 0 }\n\
         }\n",
    )
    .unwrap();
    let root = tmp.to_str().unwrap();

    // Non-web Rust crate must NOT detect rust_web
    let doc_out = Command::new(bin())
        .args(["--root", root, "--doctor", "--json"])
        .output()
        .unwrap();
    assert!(doc_out.status.success(), "{doc_out:?}");
    let doc: serde_json::Value = serde_json::from_slice(&doc_out.stdout).unwrap();
    assert_eq!(doc["files"]["rust"], 2, "{doc}");
    assert!(
        !doc.get("detected_frameworks")
            .and_then(|v| v.as_array())
            .is_some_and(|arr| arr.iter().any(|x| x == "rust_web")),
        "{doc}"
    );

    // const MAX_ITEMS and const fn helper appear in --outline
    let out_lib = Command::new(bin())
        .args(["--root", root, "--outline", "src/lib.rs", "--json"])
        .output()
        .unwrap();
    assert!(out_lib.status.success(), "{out_lib:?}");
    let lib_val: serde_json::Value = serde_json::from_slice(&out_lib.stdout).unwrap();
    let pairs: Vec<(&str, &str)> = lib_val["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| (i["kind"].as_str().unwrap(), i["name"].as_str().unwrap()))
        .collect();
    assert!(pairs.contains(&("const", "MAX_ITEMS")), "{pairs:?}");
    assert!(pairs.contains(&("fn", "helper")), "{pairs:?}");

    // use<'a> must not create bogus imports
    let f_out = Command::new(bin())
        .args(["--root", root, "--find", "iter_demo", "--json"])
        .output()
        .unwrap();
    assert!(f_out.status.success(), "{f_out:?}");
    let fval: serde_json::Value = serde_json::from_slice(&f_out.stdout).unwrap();
    assert!(
        fval["rust"].get("imports").is_none_or(|v| v.as_array().unwrap().is_empty()),
        "{fval}"
    );

    // .collect() must NOT trace to Bag::collect in another file
    let tr_out = Command::new(bin())
        .args(["--root", root, "--trace", "iter_demo", "--direction", "downstream", "--depth", "2", "--json"])
        .output()
        .unwrap();
    assert!(tr_out.status.success(), "{tr_out:?}");
    let tval: serde_json::Value = serde_json::from_slice(&tr_out.stdout).unwrap();
    let down: Vec<&str> = tval["chains"][0]
        .get("children")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().map(|c| c["label"].as_str().unwrap()).collect())
        .unwrap_or_default();
    assert!(!down.contains(&"Bag::collect"), "{down:?}");

    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn java_utf8_literals_and_config_props_boundary_no_panic() {
    let tmp = tempfile_dir("java-utf8-boundary");
    fs::create_dir_all(tmp.join("src/main/java/demo")).unwrap();
    let pad = "a".repeat(795);
    fs::write(
        tmp.join("src/main/java/demo/AppConfig.java"),
        format!(
            "package demo;\nimport org.springframework.boot.context.properties.ConfigurationProperties;\n@ConfigurationProperties(prefix = \"app\")\npublic class AppConfig {{\n    String note = \"สวัสดีภาษาไทย {pad} สวัสดี\";\n    String token = System.getenv(\"DEMO_UTF8_TOKEN\");\n}}\n"
        ),
    )
    .unwrap();
    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let find = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--find", "DEMO_UTF8_TOKEN", "--json"])
        .output()
        .unwrap();
    assert!(find.status.success(), "{find:?}");
    let val: serde_json::Value = serde_json::from_slice(&find.stdout).unwrap();
    assert!(val["env"]["DEMO_UTF8_TOKEN"]["reads"].as_array().is_some_and(|a| !a.is_empty()), "{val}");
    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn go_malformed_generic_no_panic() {
    let tmp = tempfile_dir("go-malformed-generic");
    fs::write(
        tmp.join("main.go"),
        "package main\nimport \"os\"\nfunc foo[(a string) {\n    _ = os.Getenv(a)\n}\n",
    )
    .unwrap();
    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn rust_raw_string_three_hashes_sql_and_services_config() {
    let tmp = tempfile_dir("rust-sql-hashes-svc");
    fs::create_dir_all(tmp.join("src")).unwrap();
    fs::write(
        tmp.join(".codemap.toml"),
        "[[services]]\nname = \"backend\"\nroute_files = [\"src/**/*.rs\"]\n\n[[services]]\nname = \"frontend\"\nweb_files = [\"web/**\"]\n",
    )
    .unwrap();
    fs::write(
        tmp.join("src/main.rs"),
        "use axum::{Router, routing::get};\nasync fn users() -> &'static str {\n    let _q = r###\"SELECT id, name FROM users WHERE id = 1\"###;\n    \"ok\"\n}\nfn app() -> Router { Router::new().route(\"/api/users\", get(users)) }\n",
    )
    .unwrap();
    let sql_out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--sql", "--json"])
        .output()
        .unwrap();
    assert!(sql_out.status.success(), "{sql_out:?}");
    let sql_val: serde_json::Value = serde_json::from_slice(&sql_out.stdout).unwrap();
    assert!(
        sql_val["items"]
            .as_array()
            .is_some_and(|a| a.iter().any(|s| s["sql"].as_str().is_some_and(|q| q.contains("FROM users")))),
        "{sql_val}"
    );

    fs::create_dir_all(tmp.join("web")).unwrap();
    fs::write(tmp.join("web/app.js"), "fetch('/api/users');\n").unwrap();
    let chk = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check", "--json"])
        .output()
        .unwrap();
    let chk_val: serde_json::Value = serde_json::from_slice(&chk.stdout).unwrap();
    assert!(
        chk_val["cross_port_fetches"]
            .as_array()
            .is_some_and(|a| a.iter().any(|c| c["target_server"] == "backend")),
        "{chk_val}"
    );
    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn fiber_keeps_route_group_when_chaining_use() {
    let tmp = tempfile_dir("fiber-group-use");
    fs::create_dir_all(tmp.join("app/routes")).unwrap();
    fs::write(tmp.join("go.mod"), "module demo\n\ngo 1.24\n").unwrap();
    fs::write(
        tmp.join("app/routes/todo.routes.go"),
        "package routes\n\nimport \"github.com/gofiber/fiber/v3\"\n\nfunc TodoRoutes(app fiber.Router) {\n\tr := app.Group(\"/todo\").Use(authMW)\n\tr.Post(\"/create\", createTodo)\n\tr.Get(\"/list\", getTodos)\n\n\ti := app.Group(\"/items\").Use(mw1).Use(mw2)\n\ti.Get(\"/all\", getItems)\n}\n",
    )
    .unwrap();

    for expected in ["/todo/list", "/todo/create", "/items/all"] {
        let out = Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--find", expected, "--kind", "route", "--json"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{expected}: {out:?}");
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(
            body["routes"].as_array().is_some_and(|a| a.iter().any(|r| r["path"] == expected)),
            "expected {expected}, got {body}"
        );
    }

    let outline = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--outline", "app/routes/todo.routes.go"])
        .output()
        .unwrap();
    assert!(outline.status.success(), "{outline:?}");
    let text = String::from_utf8_lossy(&outline.stdout);
    assert!(text.contains("/todo/list"), "expected /todo/list in outline, got:\n{text}");
    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn spring_unicode_and_kotlin_outlines_preserve_real_routes() {
    let root = tempfile_dir("spring-unicode-kotlin");
    fs::write(
        root.join("GreetingController.java"),
        r#"@RestController
class GreetingController {
    @GetMapping("/api/สวัสดี🙂")
    public String greeting() { return "hi"; }
}
"#,
    )
    .unwrap();
    fs::write(
        root.join("WindowsController.kt"),
        r####"@RestController
class WindowsController {
    val path = """C:\tmp\"""
    @GetMapping("/api/windows")
    fun windows(): String = "ok"
}
"####,
    )
    .unwrap();
    for (file, route) in [
        ("GreetingController.java", "/api/สวัสดี🙂"),
        ("WindowsController.kt", "/api/windows"),
    ] {
        let out = Command::new(bin())
            .current_dir(&root)
            .args(["--outline", file, "--json"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(
            body["items"].as_array().unwrap().iter().any(|item| {
                item["kind"] == "method" && item["route"] == format!("GET {route}")
            }),
            "{body}"
        );

        let out = Command::new(bin())
            .current_dir(&root)
            .args(["--find", route, "--kind", "route", "--json"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(body["routes"][0]["path"], route, "{body}");
    }
    fs::remove_dir_all(root).unwrap();
}


#[test]
fn spring_webflux_java_nest_uses_literal_path_predicates_and_keeps_scope() {
    let root = tempfile_dir("spring-webflux-nest");
    fs::write(
        root.join("Routes.java"),
        r#"import static org.springframework.web.reactive.function.server.RequestPredicates.*;
import static org.springframework.web.reactive.function.server.RouterFunctions.*;
import org.springframework.web.reactive.function.server.RequestPredicates;
import org.springframework.web.reactive.function.server.RouterFunction;

class Routes {
    RouterFunction<?> routes() {
        return nest(path("/api"), route(GET("/health"), this::handle)
            .and(nest(RequestPredicates.path /* กลุ่ม */ (
                "/users").and(accept(APPLICATION_JSON)),
                route(GET("/{id}"), this::handle)
                    .andRoute(POST(""), this::handle))))
            .andRoute(GET("/api-outside"), this::handle);
    }
}
"#,
    )
    .unwrap();
    let out = Command::new(bin())
        .current_dir(&root)
        .args(["--find", "/api", "--kind", "route", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let routes: std::collections::BTreeSet<_> = body["routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|route| {
            (
                route["method"].as_str().unwrap(),
                route["path"].as_str().unwrap(),
                route["line"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        routes,
        std::collections::BTreeSet::from([
            ("GET", "/api/health", 8),
            ("GET", "/api/users/{id}", 11),
            ("GET", "/api-outside", 13),
            ("POST", "/api/users", 12),
        ]),
        "{body}"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn spring_exchange_requires_a_server_binding_for_wiring() {
    let root = tempfile_dir("spring-exchange-binding");
    fs::write(
        root.join("Remote.java"),
        r#"package clients;
@HttpExchange("/api")
interface Remote {
    @GetExchange("/remote")
    String call();
}
"#,
    )
    .unwrap();
    fs::write(
        root.join("Published.java"),
        r#"package contracts;
@HttpExchange("/api")
public interface Published {
    @GetExchange("/published")
    String call();
}
"#,
    )
    .unwrap();
    fs::write(
        root.join("Publisher.java"),
        r#"package server;
import contracts.Published; // The implementation is in another package.
@RestController
class Publisher implements Published {
    public String call() { return "ok"; }
    @GetExchange("/api/direct")
    public String direct() { return "ok"; }
}
"#,
    )
    .unwrap();
    fs::write(
        root.join("client.js"),
        "fetch('/api/remote');\nfetch('/api/published');\nfetch('/api/direct');\n",
    )
    .unwrap();

    let out = Command::new(bin())
        .current_dir(&root)
        .args(["--check", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let unmapped = body["unmapped_fetches"].as_array().unwrap();
    assert_eq!(unmapped.len(), 1, "{body}");
    assert_eq!(unmapped[0]["raw"], "/api/remote", "{body}");
    fs::remove_dir_all(root).unwrap();
}


#[test]
fn rust_routes_keep_full_module_paths_and_multiple_mounts() {
    let root = tempfile_dir("rust-nested-module-mounts");
    for module in ["admin", "public"] {
        let dir = root.join("src").join(module);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("mod.rs"), "pub mod handlers;\n").unwrap();
        fs::write(
            dir.join("handlers.rs"),
            "use rocket::get;\n#[get(\"/health\")]\npub fn health() {}\n",
        )
        .unwrap();
    }
    fs::write(
        root.join("src/main.rs"),
        r#"
use rocket::{build, routes};
mod admin;
mod public;
fn rocket() {
    build().mount("/api/admin", routes![admin::handlers::health])
        .mount("/api/admin-legacy", routes![crate::admin::handlers::health])
        .mount("/api/public", routes![public::handlers::health]);
}
"#,
    )
    .unwrap();
    fs::write(root.join("client.js"), "fetch('/api/admin/health');\nfetch('/api/admin-legacy/health');\nfetch('/api/public/health');\n").unwrap();
    let out = Command::new(bin())
        .current_dir(&root)
        .args(["--check", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(body["coverage"]["matched_paths"], 3, "{body}");
    fs::remove_dir_all(root).unwrap();
}
