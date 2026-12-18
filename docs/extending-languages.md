# Extending `codemap-lint` with New Languages & Frameworks

`codemap-lint` separates parsing from contract checking via a 3-layer pipeline defined in [interfaces.py](../src/code_map/core/interfaces.py) and [models.py](../src/code_map/core/models.py):

1. **Adapters (`LanguageAdapter` / `FrameworkAdapter`)** inspect files and emit normalized facts into `LayerFacts` (`RouteDef`, `ApiCall`, `dom_defs`, `dom_refs`, `event_refs`, `handler_defs`, `env_reads`, `env_decls`, etc.).
2. **Checkers (`src/code_map/checkers/`)** validate contracts purely on `LayerFacts`, so new languages automatically inherit route↔fetch, method mismatch, env var, and docs checking.

## Planned Adapter Blueprints (Zero-Dependency)

### Next.js (TypeScript / React)

- **Route Discovery:** Scan `app/api/**/route.ts` and `app/api/**/route.js` for exported HTTP handler functions (`GET`, `POST`, `PUT`, `DELETE`, `PATCH`), converting `[param]` segments into `{}` so `normalize_api_path` matches `fetch(...)` calls directly.
- **Outline (`.tsx` / `.ts`):** Brace-depth + regex scanner for React components, custom hooks, exported functions, `interface`, and `type` declarations.
- **Env Reads:** Match `process.env.NAME` / `process.env["NAME"]` into `LayerFacts.env_reads`.

### Java / Spring Boot

- **Route Discovery:** Parse class-level `@RequestMapping` combined with `@GetMapping`, `@PostMapping`, `@PutMapping`, `@DeleteMapping`, `@PatchMapping` into `RouteDef`.
- **Template / Client Wiring:** Extract Thymeleaf / JSP / JS `fetch` URLs into `LayerFacts.api_calls`.
- **Outline (`.java`):** Package, class/interface/record/enum, annotations, and method line ranges.
- **Config Keys:** Match `@Value("${...}")` against `application.properties` / `application.yml`.
