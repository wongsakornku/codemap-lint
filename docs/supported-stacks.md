# Supported Stacks

Framework-specific parsing and wiring details for `codemap-lint`. See the [configuration reference](configuration.md) for customizing `api_prefixes` and optional contract rules.

## Python + Web

FastAPI (`@app` / `APIRouter` / `include_router` / `add_api_route`), Flask (`Blueprint`), Django (`urlpatterns` / `include()` / Django Ninja `@api.get` / `add_router`), HTML/Jinja2, Vanilla JS, `.env.example`, and `*.sh`.

FastAPI mount prefixes can come from source constants, settings class defaults, or arguments passed to a router factory. Settings are read statically from source.

## Next.js (TS/React)

App Router and Pages API routes under `pages/api` and `src/pages/api`, including index and dynamic paths. Direct `req.method` comparisons and switch cases supply verbs; otherwise the method is `ANY`. Outlines include React handlers, wrapped callbacks, and service methods. Axios clients imported through relative paths can use literal `baseURL` values in inline or local config objects.

## Node.js

Express routers, Fastify plugins, and Hono sub-apps with static mount prefixes. CodeMap follows Vite Connect middleware registered by dev and preview hooks. Literal mounts such as `middlewares.use('/api/jobs', handler)` appear as `ANY /api/jobs/*` and match requests at or under that prefix. Supported exact path guards can also provide HTTP methods.

CodeMap follows Express factories called with the app and Fastify autoload directories declared with a literal path relative to the registration file. Both outline formats show resolved mount prefixes.

Vite `server.proxy` / `preview.proxy` prefixes can downgrade matching requests to info in frontend-only repos (alongside Next.js `rewrites()`). TanStack Start `createFileRoute` server handlers are detected as routes. Client extraction includes generic Axios calls and same-class fetch wrappers with a literal base path.

## SvelteKit

File-based *+server.ts* / *+server.js* endpoints under *routes/* or *src/routes/*, including route groups `(group)` and dynamic params (`[id]`, `[id=int]`, `[[opt]]`). Exported HTTP verb handlers (`GET`, `POST`, `PUT`, `DELETE`, `PATCH`, `HEAD`, `OPTIONS`) are matched against client `fetch()` calls.

## tRPC

Extracts procedure definitions from `router({ ... })` / `createTRPCRouter({ ... })` as `/trpc/<namespace>.<procedure>` routes (`.query` -> `GET`, `.mutation` -> `POST`, `.subscription` -> `SUB`) and links client calls (`trpc.*` / `api.*` / `trpcClient.*` with `useQuery` / `useMutation` / `query` / `mutate`) so `--check` catches missing procedures.

## MCP (Model Context Protocol)

Extracts Python (`FastMCP` / `mcp` `@mcp.tool()` and `@mcp.resource()`) and TypeScript/JavaScript (`@modelcontextprotocol/sdk` `server.tool()` / `server.registerTool()` / `server.resource()` / `server.registerResource()`) definitions as `TOOL /mcp/tools/<name>` and `RESOURCE /mcp/resources/<uri>` entries for `--find` and `--outline`.

## Go

Gin and Echo route groups, Chi scoped routes and mounts to routers in the same package, Fiber route groups, and Go 1.22 method patterns in `net/http`. Environment reads include literal keys passed to same-package functions that forward a string parameter directly to `os.Getenv` or `os.LookupEnv`.

For a Go and HTMX project, pass a Go source file to outline and search an endpoint to trace its callers:

```bash
codemap-lint --outline internal/orders/routes.go
codemap-lint --find /api/orders
codemap-lint --check
codemap-lint --check-docs
```

## Vue

Outline and find JavaScript or TypeScript symbols in inline script blocks. Wiring checks include API calls and DOM IDs.

## HTMX

Checks root-relative request URLs in HTML and Go templates across all path prefixes. In templ components it follows static format strings passed to `fmt.Sprintf` and reports the component in the outline.

The project API prefixes control generic JavaScript URL extraction. Root-relative HTMX requests are checked across all path prefixes. See [the configuration reference](configuration.md).

## Java / Kotlin / Spring Boot & WebFlux

`--outline` supports `.java` and `.kt` classes, interfaces, data classes, objects, suspend functions, methods, functions, annotations, and Reactor operator line ranges. Route and wiring checks cover `@RequestMapping` / `@GetMapping` / `@PostMapping`, Spring WebFlux (`RouterFunctions.route()`, Kotlin `router {}` DSL, and JVM `::method` references) ↔ Thymeleaf (`th:action` / `th:href`) / JSP / JS `fetch()`, and `@Value("${...}")` ↔ `application.properties` / `application.yml` (including `@ConfigurationProperties` fields and literal `@PropertySource("classpath:...")` references).

## Robot Framework

Suite and resource files support test and keyword outlines, definition and caller search, and static traces through local resources and Python keyword libraries. RequestsLibrary calls can link to supported web routes when the destination resolves locally. See the [CLI reference](cli-reference.md) for examples and static resolution limits.
