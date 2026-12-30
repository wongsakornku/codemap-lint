use std::path::Path;

use crate::cache::FileCache;
use crate::constants::{has_ext, JS_TS_EXTS, JVM_EXTS};
use crate::models::{DiscoveredFiles, LayerFacts, ProjectConfig};

mod ast_grep;
pub mod common;
pub mod custom_rules;
mod js_route_rules;
pub mod django;
pub mod fastapi;
pub mod flask;
pub mod go_web;
pub mod mcp;
pub mod nextjs;
pub mod node_web;
pub mod rust_web;
pub mod spring;
pub mod sveltekit;
pub mod tanstack;
pub mod trpc;
pub mod vite;

pub trait FrameworkAdapter: Sync {
    fn id(&self) -> &'static str;
    fn detect(&self, files: &DiscoveredFiles, root: &Path, cache: &mut FileCache) -> bool;
    fn outline_relevant(&self, paths: &[String], cache: &mut FileCache) -> bool;
    fn detect_with_config(
        &self, files: &DiscoveredFiles, root: &Path, cache: &mut FileCache, _config: &ProjectConfig,
    ) -> bool {
        self.detect(files, root, cache)
    }
    fn outline_relevant_with_config(
        &self, paths: &[String], cache: &mut FileCache, _config: &ProjectConfig,
    ) -> bool {
        self.outline_relevant(paths, cache)
    }
    fn extract_facts(
        &self,
        files: &DiscoveredFiles,
        root: &Path,
        cache: &mut FileCache,
        config: &ProjectConfig,
    ) -> LayerFacts;
}

impl FrameworkAdapter for fastapi::FastAPIAdapter {
    fn id(&self) -> &'static str {
        self.name()
    }
    fn detect(&self, files: &DiscoveredFiles, _root: &Path, cache: &mut FileCache) -> bool {
        Self::detect(self, files, cache)
    }
    fn outline_relevant(&self, paths: &[String], cache: &mut FileCache) -> bool {
        paths.iter().any(|p| {
            if !p.ends_with(".py") {
                return false;
            }
            let txt = cache.text_ref(p);
            txt.contains("APIRouter") || txt.contains("FastAPI")
        })
    }
    fn extract_facts(
        &self,
        files: &DiscoveredFiles,
        root: &Path,
        cache: &mut FileCache,
        config: &ProjectConfig,
    ) -> LayerFacts {
        Self::extract_facts(self, files, root, cache, config)
    }
}

impl FrameworkAdapter for flask::FlaskAdapter {
    fn id(&self) -> &'static str {
        self.name()
    }
    fn detect(&self, files: &DiscoveredFiles, _root: &Path, cache: &mut FileCache) -> bool {
        Self::detect(self, files, cache)
    }
    fn outline_relevant(&self, paths: &[String], cache: &mut FileCache) -> bool {
        paths.iter().any(|p| {
            if !p.ends_with(".py") {
                return false;
            }
            let txt = cache.text_ref(p);
            txt.contains('@')
                && ((!txt.contains("APIRouter") && !txt.contains("FastAPI"))
                    || txt.contains("Blueprint")
                    || txt.contains("Flask"))
                && [".route", ".get", ".post", ".put", ".delete", ".patch"]
                    .iter()
                    .any(|verb| txt.contains(verb))
        })
    }
    fn extract_facts(
        &self,
        files: &DiscoveredFiles,
        root: &Path,
        cache: &mut FileCache,
        config: &ProjectConfig,
    ) -> LayerFacts {
        Self::extract_facts(self, files, root, cache, config)
    }
}

impl FrameworkAdapter for django::DjangoAdapter {
    fn id(&self) -> &'static str {
        self.name()
    }
    fn detect(&self, files: &DiscoveredFiles, _root: &Path, cache: &mut FileCache) -> bool {
        Self::detect(self, files, cache)
    }
    fn outline_relevant(&self, paths: &[String], cache: &mut FileCache) -> bool {
        paths.iter().any(|p| {
            if !p.ends_with(".py") {
                return false;
            }
            let txt = cache.read_text(p);
            txt.contains("urlpatterns")
                || txt.contains("NinjaAPI")
                || txt.contains("re_path(")
                || txt.contains("django.urls")
        })
    }
    fn extract_facts(
        &self,
        files: &DiscoveredFiles,
        root: &Path,
        cache: &mut FileCache,
        config: &ProjectConfig,
    ) -> LayerFacts {
        Self::extract_facts(self, files, root, cache, config)
    }
}

impl FrameworkAdapter for nextjs::NextJSAdapter {
    fn id(&self) -> &'static str {
        self.name()
    }
    fn detect(&self, files: &DiscoveredFiles, _root: &Path, cache: &mut FileCache) -> bool {
        Self::detect(self, files, cache)
    }
    fn outline_relevant(&self, paths: &[String], _cache: &mut FileCache) -> bool {
        paths.iter().any(|p| {
            if !has_ext(p, JS_TS_EXTS) {
                return false;
            }
            let norm = p.replace('\\', "/");
            let name = norm.rsplit('/').next().unwrap_or(&norm);
            name.starts_with("route.")
                || norm.contains("/pages/api/")
                || norm.starts_with("pages/api/")
                || name.starts_with("next.config.")
        })
    }
    fn extract_facts(
        &self,
        files: &DiscoveredFiles,
        root: &Path,
        cache: &mut FileCache,
        config: &ProjectConfig,
    ) -> LayerFacts {
        Self::extract_facts(self, files, root, cache, config)
    }
}

impl FrameworkAdapter for node_web::NodeWebAdapter {
    fn id(&self) -> &'static str {
        self.name()
    }
    fn detect(&self, files: &DiscoveredFiles, _root: &Path, cache: &mut FileCache) -> bool {
        Self::detect(self, files, cache)
    }
    fn outline_relevant(&self, paths: &[String], _cache: &mut FileCache) -> bool {
        paths.iter().any(|p| has_ext(p, JS_TS_EXTS))
    }
    fn extract_facts(
        &self,
        files: &DiscoveredFiles,
        root: &Path,
        cache: &mut FileCache,
        config: &ProjectConfig,
    ) -> LayerFacts {
        Self::extract_facts(self, files, root, cache, config)
    }
}

impl FrameworkAdapter for vite::ViteAdapter {
    fn id(&self) -> &'static str {
        self.name()
    }
    fn detect(&self, files: &DiscoveredFiles, _root: &Path, cache: &mut FileCache) -> bool {
        Self::detect(self, files, cache)
    }
    fn outline_relevant(&self, paths: &[String], _cache: &mut FileCache) -> bool {
        paths.iter().any(|p| {
            let name = p.rsplit(['/', '\\']).next().unwrap_or(p);
            name.starts_with("vite.config.")
        })
    }
    fn extract_facts(
        &self,
        files: &DiscoveredFiles,
        root: &Path,
        cache: &mut FileCache,
        config: &ProjectConfig,
    ) -> LayerFacts {
        Self::extract_facts(self, files, root, cache, config)
    }
}

impl FrameworkAdapter for tanstack::TanStackStartAdapter {
    fn id(&self) -> &'static str {
        self.name()
    }
    fn detect(&self, files: &DiscoveredFiles, _root: &Path, cache: &mut FileCache) -> bool {
        Self::detect(self, files, cache)
    }
    fn outline_relevant(&self, paths: &[String], cache: &mut FileCache) -> bool {
        paths.iter().any(|p| {
            has_ext(p, JS_TS_EXTS) && cache.read_text(p).contains("createFileRoute")
        })
    }
    fn extract_facts(
        &self,
        files: &DiscoveredFiles,
        root: &Path,
        cache: &mut FileCache,
        config: &ProjectConfig,
    ) -> LayerFacts {
        Self::extract_facts(self, files, root, cache, config)
    }
}

impl FrameworkAdapter for sveltekit::SvelteKitAdapter {
    fn id(&self) -> &'static str {
        self.name()
    }
    fn detect(&self, files: &DiscoveredFiles, root: &Path, _cache: &mut FileCache) -> bool {
        Self::detect(self, files, root)
    }
    fn outline_relevant(&self, paths: &[String], _cache: &mut FileCache) -> bool {
        paths.iter().any(|p| {
            let name = p.rsplit(['/', '\\']).next().unwrap_or(p);
            name.starts_with("+server.")
        })
    }
    fn extract_facts(
        &self,
        files: &DiscoveredFiles,
        root: &Path,
        cache: &mut FileCache,
        config: &ProjectConfig,
    ) -> LayerFacts {
        Self::extract_facts(self, files, root, cache, config)
    }
}

impl FrameworkAdapter for trpc::TrpcAdapter {
    fn id(&self) -> &'static str {
        self.name()
    }
    fn detect(&self, files: &DiscoveredFiles, _root: &Path, cache: &mut FileCache) -> bool {
        Self::detect(self, files, cache)
    }
    fn outline_relevant(&self, paths: &[String], cache: &mut FileCache) -> bool {
        paths.iter().any(|p| {
            if !has_ext(p, JS_TS_EXTS) {
                return false;
            }
            let txt = cache.read_text(p);
            txt.contains("router(")
                || txt.contains("router<")
                || txt.contains("createTRPCRouter(")
                || txt.contains("createTRPCRouter<")
                || txt.contains("TRPCRouterRecord")
                || txt.contains("Procedure")
        })
    }
    fn extract_facts(
        &self,
        files: &DiscoveredFiles,
        root: &Path,
        cache: &mut FileCache,
        config: &ProjectConfig,
    ) -> LayerFacts {
        Self::extract_facts(self, files, root, cache, config)
    }
}

impl FrameworkAdapter for mcp::McpAdapter {
    fn id(&self) -> &'static str {
        self.name()
    }
    fn detect(&self, files: &DiscoveredFiles, _root: &Path, cache: &mut FileCache) -> bool {
        Self::detect(self, files, cache)
    }
    fn outline_relevant(&self, paths: &[String], cache: &mut FileCache) -> bool {
        paths.iter().any(|p| {
            if !(p.ends_with(".py") || has_ext(p, JS_TS_EXTS)) {
                return false;
            }
            let txt = cache.read_text(p);
            (txt.contains("FastMCP")
                || txt.contains("fastmcp")
                || txt.contains("McpServer")
                || txt.contains("from mcp")
                || txt.contains("import mcp")
                || txt.contains("@modelcontextprotocol/"))
                && [".tool", ".registerTool", ".addTool", ".resource", ".registerResource", ".addResource"]
                    .iter()
                    .any(|kw| txt.contains(kw))
        })
    }
    fn extract_facts(
        &self,
        files: &DiscoveredFiles,
        root: &Path,
        cache: &mut FileCache,
        config: &ProjectConfig,
    ) -> LayerFacts {
        Self::extract_facts(self, files, root, cache, config)
    }
}

impl FrameworkAdapter for spring::SpringBootAdapter {
    fn id(&self) -> &'static str {
        self.name()
    }
    fn detect(&self, files: &DiscoveredFiles, _root: &Path, cache: &mut FileCache) -> bool {
        Self::detect(self, files, cache)
    }
    fn outline_relevant(&self, paths: &[String], cache: &mut FileCache) -> bool {
        paths.iter().any(|p| {
            if !has_ext(p, JVM_EXTS) {
                return false;
            }
            let txt = cache.read_text(p);
            txt.contains("Mapping")
                || txt.contains("Exchange")
                || txt.contains("RouterFunction")
                || txt.contains("coRouter")
                || txt.contains("router {")
                || txt.contains("router{")
        })
    }
    fn extract_facts(
        &self,
        files: &DiscoveredFiles,
        root: &Path,
        cache: &mut FileCache,
        config: &ProjectConfig,
    ) -> LayerFacts {
        Self::extract_facts(self, files, root, cache, config)
    }
}

impl FrameworkAdapter for go_web::GoWebAdapter {
    fn id(&self) -> &'static str {
        self.name()
    }
    fn detect(&self, files: &DiscoveredFiles, _root: &Path, cache: &mut FileCache) -> bool {
        Self::detect(self, files, cache)
    }
    fn outline_relevant(&self, paths: &[String], _cache: &mut FileCache) -> bool {
        paths.iter().any(|p| p.ends_with(".go"))
    }
    fn extract_facts(
        &self,
        files: &DiscoveredFiles,
        root: &Path,
        cache: &mut FileCache,
        config: &ProjectConfig,
    ) -> LayerFacts {
        Self::extract_facts(self, files, root, cache, config)
    }
}

impl FrameworkAdapter for rust_web::RustWebAdapter {
    fn id(&self) -> &'static str {
        "rust_web"
    }
    fn detect(&self, files: &DiscoveredFiles, _root: &Path, cache: &mut FileCache) -> bool {
        Self::detect(self, files, cache)
    }
    fn outline_relevant(&self, paths: &[String], _cache: &mut FileCache) -> bool {
        paths.iter().any(|p| p.ends_with(".rs"))
    }
    fn extract_facts(
        &self,
        files: &DiscoveredFiles,
        root: &Path,
        cache: &mut FileCache,
        config: &ProjectConfig,
    ) -> LayerFacts {
        Self::extract_facts(self, files, root, cache, config)
    }
}

impl FrameworkAdapter for custom_rules::CustomRulesAdapter {
    fn id(&self) -> &'static str {
        self.name()
    }
    fn detect(&self, files: &DiscoveredFiles, _root: &Path, cache: &mut FileCache) -> bool {
        Self::detect(self, files, cache)
    }
    fn outline_relevant(&self, paths: &[String], cache: &mut FileCache) -> bool {
        Self::outline_relevant(self, paths, cache)
    }
    fn detect_with_config(
        &self, files: &DiscoveredFiles, _root: &Path, cache: &mut FileCache, config: &ProjectConfig,
    ) -> bool {
        self.detect_with_rules(files, cache, &config.route_rules)
    }
    fn outline_relevant_with_config(
        &self, paths: &[String], cache: &mut FileCache, config: &ProjectConfig,
    ) -> bool {
        self.outline_relevant_with_rules(paths, cache, &config.route_rules)
    }
    fn extract_facts(
        &self,
        files: &DiscoveredFiles,
        root: &Path,
        cache: &mut FileCache,
        config: &ProjectConfig,
    ) -> LayerFacts {
        Self::extract_facts(self, files, root, cache, config)
    }
}

pub const ALL_ADAPTERS: &[&dyn FrameworkAdapter] = &[
    &fastapi::FastAPIAdapter,
    &flask::FlaskAdapter,
    &django::DjangoAdapter,
    &nextjs::NextJSAdapter,
    &node_web::NodeWebAdapter,
    &vite::ViteAdapter,
    &tanstack::TanStackStartAdapter,
    &sveltekit::SvelteKitAdapter,
    &trpc::TrpcAdapter,
    &mcp::McpAdapter,
    &spring::SpringBootAdapter,
    &go_web::GoWebAdapter,
    &rust_web::RustWebAdapter,
    &custom_rules::CustomRulesAdapter,
];
