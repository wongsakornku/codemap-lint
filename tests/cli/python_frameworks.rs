use std::fs;
use std::process::Command;
use crate::common::{bin, tempfile_dir};

#[test]
fn fastapi_finds_routes_in_router_factories() {
    let tmp = tempfile_dir("router-factories");
    fs::write(
        tmp.join("server.py"),
        r#"from fastapi import APIRouter

router = APIRouter(prefix="/api/global")

@router.get("/status")
def global_status():
    return {}

def build_feed_router():
    router = APIRouter(prefix="/api/feed")

    @router.get("/health")
    async def feed_health():
        return {}

    return router

async def build_admin_router():
    router: APIRouter = APIRouter(prefix="/api/admin")

    @router.post("/status")
    def admin_status():
        return {}

    return router
"#,
    )
    .unwrap();
    fs::create_dir_all(tmp.join("static")).unwrap();
    fs::write(
        tmp.join("static/app.js"),
        "fetch('/api/global/status');\nfetch('/api/feed/health');\nfetch('/api/admin/status', {method: 'POST'});\n",
    )
    .unwrap();

    let root = tmp.to_str().unwrap();
    let out = Command::new(bin())
        .args(["--root", root, "--find", "/api/feed/health", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(result["routes"][0]["path"], "/api/feed/health", "{result}");
    assert_eq!(result["fetches"][0]["route_trace"]["status"], "matched", "{result}");

    let out = Command::new(bin())
        .args(["--root", root, "--check", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(result["coverage"]["route_paths"], 3, "{result}");
    assert_eq!(result["coverage"]["matched_paths"], 3, "{result}");
    assert_eq!(result["coverage"]["checked_requests"], 3, "{result}");
}


#[test]
fn fastapi_resolves_settings_and_factory_mount_prefixes() {
    let tmp = tempfile_dir("fastapi_static_prefixes");
    fs::create_dir_all(tmp.join("backend/app")).unwrap();
    fs::write(tmp.join("backend/app/settings.py"), r#"class Settings:
    API_PREFIX: str = "/api"

def get_settings() -> Settings:
    return settings_for_current_environment()
"#).unwrap();
    fs::write(tmp.join("backend/app/routes.py"), r#"from fastapi import APIRouter
def make_router(*, prefix="/device"):
    api = APIRouter(prefix=prefix)
    @api.get("/{id}")
    def get_device(id): pass
    return api
"#).unwrap();
    fs::write(tmp.join("backend/app/main.py"), r#"from fastapi import FastAPI, APIRouter
from app.routes import make_router as device_router
from app.settings import get_settings

app = FastAPI()
parent = APIRouter(prefix="/v1")
parent.include_router(device_router())

def configure():
    settings = get_settings()
    app.include_router(parent, prefix=settings.API_PREFIX)

app.include_router(device_router(prefix="/unit"), prefix="/v2")
"#).unwrap();
    fs::write(tmp.join("index.html"), concat!(
        "<button hx-get=\"/api/v1/device/{{ device.id }}\">Default</button>\n",
        "<button hx-get=\"/v2/unit/42\">Override</button>\n",
    )).unwrap();
    let check = Command::new(bin()).current_dir(&tmp).arg("--check").output().unwrap();
    assert!(check.status.success(), "{}", String::from_utf8_lossy(&check.stdout));
    let found = Command::new(bin()).current_dir(&tmp)
        .args(["--find", "/api/v1/device/42", "--kind", "route", "--json"]).output().unwrap();
    let result: serde_json::Value = serde_json::from_slice(&found.stdout).unwrap();
    assert_eq!(result["routes"][0]["path"], "/api/v1/device/{id}");
    assert_eq!(result["routes"][0]["line"], 4);
    for style in ["--compact", "--full"] {
        let outline = Command::new(bin()).current_dir(&tmp)
            .args(["--outline", "backend/app/routes.py", style]).output().unwrap();
        let text = String::from_utf8_lossy(&outline.stdout);
        assert!(text.contains("GET /api/v1/device/{id}"), "{text}");
        assert!(text.contains("GET /v2/unit/{id}"), "{text}");
        assert!(!text.contains("GET /{id}"), "{text}");
    }
    fs::remove_dir_all(&tmp).ok();
}


#[test]
fn django_urlpatterns_include_and_ninja_routes() {
    let tmp = tempfile_dir("django-routes");
    fs::create_dir_all(tmp.join("orders")).unwrap();
    fs::write(
        tmp.join("urls.py"),
        "from django.urls import include, path\n\nurlpatterns = [\n    path('api/', include('orders.urls')),\n    path('health/', health_check),\n]\n",
    )
    .unwrap();
    fs::write(
        tmp.join("orders/urls.py"),
        "from django.urls import path\nfrom . import views\n\nurlpatterns = [\n    path('orders/', views.list_orders),\n    path('orders/<int:id>/', views.OrderView.as_view()),\n]\n",
    )
    .unwrap();
    fs::write(
        tmp.join("orders/api.py"),
        "from ninja import NinjaAPI, Router\n\napi = NinjaAPI()\nitems = Router()\n\n@items.get('/items')\ndef list_items(request):\n    return []\n\napi.add_router('/v2', items)\n",
    )
    .unwrap();

    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--find", "/api/orders", "--kind", "route", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let routes = body["routes"].as_array().unwrap();
    assert!(routes.iter().any(|r| r["path"] == "/api/orders/" && r["handler"] == "views.list_orders"), "{body}");

    let ninja_out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--find", "/v2/items", "--kind", "route", "--json"])
        .output()
        .unwrap();
    assert!(ninja_out.status.success(), "{ninja_out:?}");
    let ninja_body: serde_json::Value = serde_json::from_slice(&ninja_out.stdout).unwrap();
    let ninja_routes = ninja_body["routes"].as_array().unwrap();
    assert!(ninja_routes.iter().any(|r| r["method"] == "GET" && r["path"] == "/v2/items" && r["handler"] == "list_items"), "{ninja_body}");

    let doc_out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--doctor", "--json"])
        .output()
        .unwrap();
    let doc: serde_json::Value = serde_json::from_slice(&doc_out.stdout).unwrap();
    assert!(doc["detected_frameworks"].as_array().unwrap().iter().any(|v| v == "django"), "{doc}");

    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn django_multilevel_include_and_augassign() {
    let tmp = tempfile_dir("django-multilevel");
    fs::create_dir_all(tmp.join("api/users")).unwrap();
    fs::write(
        tmp.join("urls.py"),
        "from django.urls import include, path\nurlpatterns = []\nurlpatterns += [path('api/', include('api.urls'))]\n",
    )
    .unwrap();
    fs::write(
        tmp.join("api/urls.py"),
        "from django.urls import include, path\nurlpatterns = [path('v1/', include('api.users.urls'))]\n",
    )
    .unwrap();
    fs::write(
        tmp.join("api/users/urls.py"),
        "from django.urls import path\nurlpatterns = [path('profile/', profile_view)] + [path('settings/', settings_view)]\n",
    )
    .unwrap();
    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--find", "/api/v1/profile", "--kind", "route", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let routes = body["routes"].as_array().unwrap();
    assert!(routes.iter().any(|r| r["path"] == "/api/v1/profile/"), "{body}");

    let out2 = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--find", "/api/v1/settings", "--kind", "route", "--json"])
        .output()
        .unwrap();
    let body2: serde_json::Value = serde_json::from_slice(&out2.stdout).unwrap();
    assert!(body2["routes"].as_array().unwrap().iter().any(|r| r["path"] == "/api/v1/settings/"), "{body2}");

    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn flask_resolves_cross_file_blueprint_url_prefixes() {
    let tmp = tempfile_dir("flask-cross-file-bp-prefix");
    fs::create_dir_all(tmp.join("app/auth")).unwrap();
    fs::create_dir_all(tmp.join("app/api")).unwrap();
    fs::create_dir_all(tmp.join("app/admin")).unwrap();
    fs::write(
        tmp.join("app/__init__.py"),
        "from flask import Flask\n\ndef create_app():\n    app = Flask(__name__)\n    from .auth import auth as auth_blueprint\n    app.register_blueprint(auth_blueprint, url_prefix='/auth')\n    from .api import api as api_blueprint\n    app.register_blueprint(api_blueprint, url_prefix='/api/v1')\n    from .admin import admin\n    app.register_blueprint(admin)\n    return app\n",
    )
    .unwrap();
    fs::write(
        tmp.join("app/auth/__init__.py"),
        "from flask import Blueprint\n\nauth = Blueprint('auth', __name__)\nfrom . import views\n",
    )
    .unwrap();
    fs::write(
        tmp.join("app/auth/views.py"),
        "from . import auth\n\n@auth.route('/login', methods=['GET', 'POST'])\ndef login():\n    return 'ok'\n",
    )
    .unwrap();
    fs::write(
        tmp.join("app/api/__init__.py"),
        "from flask import Blueprint\n\napi = Blueprint('api', __name__)\nfrom . import posts\n",
    )
    .unwrap();
    fs::write(
        tmp.join("app/api/posts.py"),
        "from app.api import api as api_bp\n\n@api_bp.route('/posts/')\ndef get_posts():\n    return []\n",
    )
    .unwrap();
    fs::write(
        tmp.join("app/admin/__init__.py"),
        "from flask import Blueprint\n\nadmin = Blueprint('admin', __name__, url_prefix='/admin')\nfrom . import views\n",
    )
    .unwrap();
    fs::write(
        tmp.join("app/admin/views.py"),
        "from . import admin\n\n@admin.route('/panel')\ndef panel():\n    return 'panel'\n",
    )
    .unwrap();

    for (query, expected) in [
        ("/auth/login", "/auth/login"),
        ("/api/v1/posts", "/api/v1/posts/"),
        ("/admin/panel", "/admin/panel"),
    ] {
        let out = Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--find", query, "--kind", "route", "--json"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{query}: {out:?}");
        let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(
            body["routes"].as_array().is_some_and(|a| a.iter().any(|r| r["path"] == expected)),
            "expected {expected} for {query}, got {body}"
        );
    }

    let outline = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--outline", "app/api/posts.py"])
        .output()
        .unwrap();
    assert!(outline.status.success(), "{outline:?}");
    let text = String::from_utf8_lossy(&outline.stdout);
    assert!(text.contains("/api/v1/posts/"), "expected prefixed outline, got:\n{text}");
    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn flask_resolves_blueprint_imports_inside_if_and_try_blocks() {
    let tmp = tempfile_dir("flask-nested-block-imports");
    fs::create_dir_all(tmp.join("app/admin")).unwrap();
    fs::create_dir_all(tmp.join("app/beta")).unwrap();
    fs::write(
        tmp.join("app/__init__.py"),
        "from flask import Flask\n\n"
            .to_string()
            + "def create_app(cfg):\n"
            + "    app = Flask(__name__)\n"
            + "    if cfg.get('ENABLE_ADMIN'):\n"
            + "        from .admin import admin_bp\n"
            + "        app.register_blueprint(admin_bp, url_prefix='/admin')\n"
            + "    try:\n"
            + "        from .beta import beta_bp\n"
            + "        app.register_blueprint(beta_bp, url_prefix='/beta')\n"
            + "    except ImportError:\n"
            + "        pass\n"
            + "    return app\n",
    )
    .unwrap();
    fs::write(
        tmp.join("app/admin/__init__.py"),
        "from flask import Blueprint\n\n"
            .to_string()
            + "admin_bp = Blueprint('admin', __name__)\n\n"
            + "@admin_bp.route('/users')\n"
            + "def list_users():\n"
            + "    return []\n",
    )
    .unwrap();
    fs::write(
        tmp.join("app/beta/__init__.py"),
        "from flask import Blueprint\n\n"
            .to_string()
            + "beta_bp = Blueprint('beta', __name__)\n\n"
            + "@beta_bp.get('/flags')\n"
            + "def list_flags():\n"
            + "    return []\n",
    )
    .unwrap();

    let body: serde_json::Value = serde_json::from_slice(
        &Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--find", "/admin/users", "--kind", "route", "--json"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert!(
        body["routes"].as_array().is_some_and(|a| a.iter().any(|r| r["path"] == "/admin/users")),
        "expected /admin/users from if-block import: {body}"
    );
    let beta: serde_json::Value = serde_json::from_slice(
        &Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--find", "/beta/flags", "--kind", "route", "--json"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert!(
        beta["routes"].as_array().is_some_and(|a| a.iter().any(|r| r["path"] == "/beta/flags")),
        "expected /beta/flags from try-block import: {beta}"
    );
    fs::remove_dir_all(tmp).unwrap();
}
