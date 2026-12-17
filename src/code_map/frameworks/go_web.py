"""Extract statically visible Gin, Echo, Chi, Fiber, and net/http routes."""
from __future__ import annotations

import posixpath
import re
from collections import defaultdict
from pathlib import Path
from typing import NamedTuple

from code_map.core.cache import FileCache
from code_map.core.models import DiscoveredFiles, LayerFacts, ProjectConfig, RouteDef
from code_map.discovery import rel_path
from code_map.frameworks.common import join_url_prefix, normalize_api_path, route_service_for
from code_map.parsers.go_lang import GoSource, is_go_identifier

_FRAMEWORK_IMPORTS = {
    "github.com/gin-gonic/gin": "gin",
    "github.com/labstack/echo": "echo",
    "github.com/go-chi/chi": "chi",
    "github.com/gofiber/fiber": "fiber",
    "net/http": "http",
}
_CONSTRUCTORS = {
    "gin": {"New", "Default"},
    "echo": {"New"},
    "chi": {"NewRouter", "NewMux"},
    "fiber": {"New"},
    "http": {"NewServeMux"},
}
_ROUTER_TYPES = {
    "gin": {"Engine", "RouterGroup", "IRouter", "IRoutes"},
    "echo": {"Echo", "Group"},
    "chi": {"Router", "Mux"},
    "fiber": {"App", "Router", "Group"},
    "http": {"ServeMux"},
}
_HTTP_VERBS = {"GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS", "CONNECT", "TRACE"}
_HTTP_PATTERN = re.compile(r"(?:(?P<method>[A-Z]+)[ \t]+)?(?:[^/\s]+)?(?P<path>/\S*)\Z")
_MODULE_PATH = re.compile(r'^\s*module[ \t]+(?:"([^"]+)"|([^\s"]+))', re.MULTILINE)
RouterId = tuple[str, int]


class GoFunction(NamedTuple):
    package: str
    name: str


class Resource(NamedTuple):
    package: str
    name: str


class Router(NamedTuple):
    owner: RouterId
    framework: str
    prefix: str = ""


Binding = Router | Resource | None


class Endpoint(NamedTuple):
    method: str
    path: str
    line: int


class Mount(NamedTuple):
    router: Router
    path: str
    target: RouterId | GoFunction


class Registration(NamedTuple):
    function: GoFunction
    argument: int
    router: Router


def _framework(path: str) -> str:
    base = re.sub(r"/v[0-9]+$", "", path)
    return _FRAMEWORK_IMPORTS.get(base, "")


def _with_prefix(prefix: str, path: str) -> str:
    if not path:
        return prefix or "/"
    return prefix.rstrip("/") + "/" + path.lstrip("/")


def _package_imports(
    files: DiscoveredFiles, root: Path, cache: FileCache, packages: set[str],
) -> dict[str, str]:
    modules: dict[str, str] = {}
    for fp in files.all_files:
        if Path(fp).name != "go.mod":
            continue
        if match := _MODULE_PATH.search(cache.read_text(fp)):
            modules[posixpath.dirname(rel_path(fp, root))] = match[1] or match[2]
    imports: dict[str, str] = {}
    for package in sorted(packages):
        directory = package
        while directory not in modules and directory:
            directory = posixpath.dirname(directory)
        if directory in modules:
            relative = posixpath.relpath(package or ".", directory or ".")
            path = modules[directory] if relative == "." else modules[directory] + "/" + relative
            imports[path] = package
    return imports


class GoWebFile:
    def __init__(
        self, rel: str, go: GoSource, packages: dict[str, str], package_names: dict[str, str],
    ) -> None:
        self.rel = rel
        self.go = go
        self.package = posixpath.dirname(rel)
        self.imports = {
            item.alias: framework
            for item in go.imports
            if item.alias not in ("_", ".") and (framework := _framework(item.path))
        }
        self.local_imports: dict[str, str] = {}
        for item in go.imports:
            if item.alias not in ("_", ".") and item.path in packages:
                package = packages[item.path]
                alias = item.alias if item.explicit_alias else package_names.get(package, item.alias)
                self.local_imports[alias] = package
        self.routers: dict[RouterId, str] = {}
        self.entry_frameworks: set[str] = set()
        self.routes: dict[RouterId, list[Endpoint]] = defaultdict(list)
        self.mounts: list[Mount] = []
        self.factories: dict[GoFunction, set[RouterId]] = defaultdict(set)
        self.registrations: list[Registration] = []
        self.router_parameters: dict[tuple[GoFunction, int], Router] = {}
        self._scopes: list[tuple[int, dict[str, Binding]]] = [(-1, {})]
        self._parameters: dict[int, dict[str, Binding]] = {}
        self._functions: list[tuple[int, GoFunction | None]] = []
        self._declarations = {decl.start: decl for decl in go.declarations() if decl.kind in ("fn", "method")}
        self._returns: dict[GoFunction, str | Resource] = {}

    def _new_router(self, index: int, framework: str) -> Router:
        owner = (self.rel, index)
        self.routers[owner] = framework
        if self.go.text(1) == "main" and self._functions and self._functions[-1][1] == GoFunction(self.package, "main"):
            self.entry_frameworks.add(framework)
        return Router(owner, framework)

    def _lookup(self, name: str) -> Binding:
        for _, scope in reversed(self._scopes):
            if name in scope:
                return scope[name]
        return None

    def _bind(self, name: str, value: Binding, *, assign: bool = False) -> None:
        if assign:
            for _, scope in reversed(self._scopes):
                if name in scope:
                    scope[name] = value
                    return
        self._scopes[-1][1][name] = value

    def _signature(self, index: int) -> tuple[int, int] | None:
        go = self.go
        decl = self._declarations.get(index)
        parameters = decl.name_index + 1 if decl else index + 1
        if go.text(parameters) == "[":
            parameters = go.closes.get(parameters, parameters) + 1
        if go.text(parameters) == "(" and (body := go.function_body(parameters)) is not None:
            return parameters, body
        return None

    def _type(self, start: int, end: int) -> str | Resource | None:
        go = self.go
        if go.text(start) == "*":
            start += 1
        if start + 3 == end and go.text(start + 1) == ".":
            alias, _, name = go.words(start, end)
            framework = self.imports.get(alias, "")
            if name in _ROUTER_TYPES.get(framework, ()):
                return framework
            if alias in self.local_imports:
                return Resource(self.local_imports[alias], name)
        if start + 1 == end and is_go_identifier(go.text(start)):
            return Resource(self.package, go.text(start))
        return None

    def return_types(self) -> dict[GoFunction, str | Resource]:
        result: dict[GoFunction, str | Resource] = {}
        for index, decl in self._declarations.items():
            if not (signature := self._signature(index)):
                continue
            parameters, body = signature
            start = self.go.closes[parameters] + 1
            if self.go.text(start) == "(":
                parts = self.go.parts(start)
                if parts:
                    start, body = parts[0]
            if kind := self._type(start, body):
                result[GoFunction(self.package, decl.name)] = kind
        return result

    def _parameter_bindings(self, parameters: int, function: GoFunction | None) -> dict[str, Binding]:
        names: list[tuple[int, int]] = []
        bindings: dict[str, Binding] = {}
        for argument, (start, end) in enumerate(self.go.parts(parameters)):
            name = self.go.text(start)
            if not is_go_identifier(name):
                continue
            names.append((argument, start))
            if end == start + 1:
                continue
            kind = self._type(start + 1, end)
            for position, index in names:
                if isinstance(kind, str):
                    router = self._new_router(index, kind)
                    if function is not None:
                        self.router_parameters[function, position] = router
                    bindings[self.go.text(index)] = router
                else:
                    bindings[self.go.text(index)] = kind
            names.clear()
        return bindings

    def _callee(self, index: int) -> tuple[GoFunction, int] | None:
        go = self.go
        name = go.text(index)
        if go.text(index + 1) == "(":
            return GoFunction(self.package, name), index + 1
        if go.text(index + 1) == "." and go.text(index + 3) == "(":
            method = go.text(index + 2)
            if isinstance(receiver := self._lookup(name), Resource):
                return GoFunction(receiver.package, f"{receiver.name}.{method}"), index + 3
            if receiver is None and name in self.local_imports:
                return GoFunction(self.local_imports[name], method), index + 3
        return None

    def _call_result(self, function: GoFunction, index: int) -> Binding:
        result = self._returns.get(function)
        if isinstance(result, str):
            # Give each call its own router so it can be mounted at a different prefix.
            router = self._new_router(index, result)
            self.mounts.append(Mount(router, "", function))
            return router
        return result

    def _value(self, start: int) -> tuple[Binding, int]:
        go = self.go
        index = start + (go.text(start) == "&")
        word = go.text(index)
        if not is_go_identifier(word):
            return None, index
        value = self._lookup(word)
        next_index = index + 1
        selector = go.text(index + 1) == "."
        if (callee := self._callee(index)) and callee[1] in go.closes:
            function, opening = callee
            value = self._call_result(function, index)
            next_index = go.closes[opening] + 1
        elif value is None and selector:
            member = go.text(index + 2)
            opening = index + 3
            framework = self.imports.get(word, "")
            if opening in go.closes and go.text(opening) == "(" and member in _CONSTRUCTORS.get(framework, ()):
                value = self._new_router(index, framework)
                next_index = go.closes[opening] + 1
            elif word in self.local_imports and go.text(opening) == "{":
                value = Resource(self.local_imports[word], member)
                next_index = go.closes.get(opening, opening) + 1
        elif value is None and go.text(next_index) == "{" and next_index in go.closes:
            value = Resource(self.package, word)
            next_index = go.closes[next_index] + 1

        while value is not None and go.text(next_index) == "." and go.text(next_index + 2) == "(":
            method = go.text(next_index + 1)
            opening = next_index + 2
            if opening not in go.closes:
                break
            if isinstance(value, Resource):
                value = self._call_result(GoFunction(value.package, f"{value.name}.{method}"), next_index)
            elif method == "Group":
                args = go.parts(opening)
                path = go.string(*args[0]) if args else None
                value = value._replace(prefix=join_url_prefix(value.prefix, path)) if path is not None else None
            elif method != "With" or value.framework != "chi":
                value = None
            next_index = go.closes[opening] + 1
        return value, next_index

    def _assignment(self, index: int) -> None:
        go = self.go
        name = go.text(index - 1)
        if is_go_identifier(name) and go.text(index - 2) not in (".", ","):
            value, _ = self._value(index + 1)
            self._bind(name, value, assign=go.text(index) == "=")

    def _registration(self, index: int) -> None:
        if not (callee := self._callee(index)):
            return
        function, opening = callee
        for argument, (start, end) in enumerate(self.go.parts(opening)):
            if isinstance(self._lookup(self.go.text(start)), Router):
                router, stop = self._value(start)
                if isinstance(router, Router) and stop == end:
                    self.registrations.append(Registration(function, argument, router))

    def collect(self, returns: dict[GoFunction, str | Resource]) -> None:
        self._returns = returns
        go = self.go
        for i, token in enumerate(go.tokens):
            word = token.text
            while len(self._scopes) > 1 and i >= self._scopes[-1][0]:
                self._scopes.pop()
            while self._functions and i >= self._functions[-1][0]:
                self._functions.pop()
            if word == "{" and i in go.closes:
                self._scopes.append((go.closes[i], self._parameters.pop(i, {})))
            elif word == "func" and i not in self._declarations and go.text(i + 1) != "(":
                continue
            elif word == "func" and (signature := self._signature(i)):
                parameters, body = signature
                decl = self._declarations.get(i)
                function = GoFunction(self.package, decl.name) if decl else None
                if body not in self._parameters:
                    bindings = self._parameter_bindings(parameters, function)
                    if decl and decl.kind == "method":
                        name = go.text(i + 2)
                        bindings[name] = Resource(self.package, decl.name.split(".", 1)[0])
                    self._parameters[body] = bindings
                self._functions.append((go.closes[body], function))
            elif word in (":=", "="):
                self._assignment(i)
            elif word == "return" and self._functions and (function := self._functions[-1][1]):
                value, _ = self._value(i + 1)
                if isinstance(value, Router):
                    self.factories[function].add(value.owner)
            elif go.text(i - 1) != "." and (next_word := go.text(i + 1)) in (".", "(") and is_go_identifier(word):
                router = self._lookup(word)
                if not router and self.imports.get(word) == "http" and go.text(i + 2) in ("Handle", "HandleFunc"):
                    router = self._new_router(i, "http")
                if isinstance(router, Router) and next_word == ".":
                    self._call(router, i + 2, token.line)
                else:
                    self._registration(i)

    def _method(self, span: tuple[int, int]) -> str:
        start, end = span
        if (name := self.go.string(start, end)) is not None:
            return name.upper()
        if end == start + 3:
            receiver, dot, method = self.go.words(start, end)
            if dot == "." and method.startswith("Method") and self.imports.get(receiver) in ("http", "fiber"):
                return method[6:].upper()
        return ""

    def _call(self, router: Router, method_index: int, line: int) -> None:
        go = self.go
        method = go.text(method_index)
        opening = method_index + 1
        if go.text(opening) != "(" or opening not in go.closes:
            return
        if router.framework == "chi" and method == "With":
            close = go.closes[opening]
            while go.words(close + 1, close + 4) == (".", "With", "(") and close + 3 in go.closes:
                close = go.closes[close + 3]
            if go.text(close + 1) == ".":
                self._call(router, close + 2, line)
            return

        args = go.parts(opening)
        if not args:
            return
        framework = router.framework
        if framework == "chi" and method in ("Route", "Group"):
            path = go.string(*args[0]) if method == "Route" else ""
            handler_index = 1 if method == "Route" else 0
            if path is not None and len(args) > handler_index:
                func = args[handler_index][0]
                if go.text(func) == "func" and (signature := self._signature(func)):
                    parameters, body = signature
                    callback_receiver = go.text(parameters + 1)
                    self._parameters[body] = {
                        callback_receiver: router._replace(prefix=join_url_prefix(router.prefix, path)),
                    }
            return

        if framework == "chi" and method == "Mount" and len(args) >= 2:
            path = go.string(*args[0])
            start, end = args[1]
            if path is not None:
                callee = self._callee(start)
                if callee and go.closes.get(callee[1]) == end - 1:
                    self.mounts.append(Mount(router, path, callee[0]))
                else:
                    target, stop = self._value(start)
                    if isinstance(target, Router) and stop == end:
                        self.mounts.append(Mount(router, path, target.owner))
            return

        path_arg = 0
        verbs: list[str]
        upper = method.upper()
        if framework == "http":
            if method not in ("Handle", "HandleFunc"):
                return
            pattern = go.string(*args[0])
            match = _HTTP_PATTERN.fullmatch(pattern.strip()) if pattern else None
            if match:
                verb = match["method"] or "ANY"
                path = match["path"].removesuffix("{$}")
                self.routes[router.owner].append(Endpoint(verb, path, line))
            return
        if (framework, method) in {
            ("gin", "Handle"), ("chi", "Method"), ("chi", "MethodFunc"), ("echo", "Add"),
        }:
            path_arg = 1
            verbs = [self._method(args[0])]
        elif (framework, method) in (("echo", "Match"), ("fiber", "Add")):
            path_arg = 1
            start, end = args[0]
            while start < end and go.text(start) != "{":
                start = go.closes.get(start, start) + 1
            methods = go.parts(start) if start < end else [args[0]]
            verbs = [self._method(span) for span in methods]
        elif (framework, method) in {
            ("gin", "Any"), ("echo", "Any"), ("fiber", "All"), ("chi", "Handle"), ("chi", "HandleFunc"),
        }:
            verbs = ["ANY"]
        elif upper in _HTTP_VERBS and method == (upper if framework in ("gin", "echo") else upper.title()):
            verbs = [upper]
        else:
            return
        if len(args) > path_arg and (path := go.string(*args[path_arg])) is not None:
            path = _with_prefix(router.prefix, path)
            self.routes[router.owner].extend(Endpoint(verb, path, line) for verb in verbs if verb)


class GoWebAdapter:
    name = "go_web"

    def detect(self, files: DiscoveredFiles, cache: FileCache) -> bool:
        return bool(files.go_files)

    def extract_facts(self, files: DiscoveredFiles, root: Path, cache: FileCache, config: ProjectConfig) -> LayerFacts:
        facts = LayerFacts()
        owners: set[RouterId] = set()
        routes: dict[RouterId, list[Endpoint]] = {}
        mounts: list[Mount] = []
        factories: dict[GoFunction, set[RouterId]] = defaultdict(set)
        parameters: dict[tuple[GoFunction, int], Router] = {}
        registrations: list[Registration] = []
        sources = {rel_path(fp, root): cache.read_go(fp) for fp in files.go_files}
        if not any(_framework(item.path) for go in sources.values() for item in go.imports):
            return facts
        package_names = {posixpath.dirname(rel): go.text(1) for rel, go in sources.items() if go.text(0) == "package"}
        packages = _package_imports(files, root, cache, set(package_names))
        modules = [GoWebFile(rel, go, packages, package_names) for rel, go in sources.items()]
        returns: dict[GoFunction, str | Resource] = {}
        for module in modules:
            returns.update(module.return_types())
        for module in modules:
            module.collect(returns)
            owners.update(module.routers)
            routes.update(module.routes)
            mounts.extend(module.mounts)
            for function, targets in module.factories.items():
                factories[function].update(targets)
            parameters.update(module.router_parameters)
            registrations.extend(module.registrations)

        for registration in registrations:
            target = parameters.get((registration.function, registration.argument))
            if target and target.framework == registration.router.framework:
                mounts.append(Mount(registration.router, "", target.owner))

        children: dict[RouterId, list[tuple[RouterId, str]]] = defaultdict(list)
        incoming: set[RouterId] = set()
        for mount in mounts:
            targets = sorted(factories.get(mount.target, ())) if isinstance(mount.target, GoFunction) else (mount.target,)
            for target in targets:
                children[mount.router.owner].append((target, join_url_prefix(mount.router.prefix, mount.path)))
                incoming.add(target)

        visited: set[RouterId] = set()
        seen: set[tuple[RouterId, str]] = set()
        services: dict[str, str] = {}

        def walk(start: RouterId, *, mount_unresolved: bool = False) -> None:
            stack = [(start, "", frozenset())]
            while stack:
                owner, prefix, ancestors = stack.pop()
                if owner in ancestors or (owner, prefix) in seen:
                    continue
                visited.add(owner)
                seen.add((owner, prefix))
                rel = owner[0]
                if rel not in services:
                    services[rel] = route_service_for(rel, config)
                for route in routes.get(owner, ()):
                    path = _with_prefix(prefix, route.path)
                    facts.routes.append(RouteDef(
                        route.method, path, normalize_api_path(path), rel, route.line, services[rel], mount_unresolved,
                    ))
                stack.extend(
                    (child, join_url_prefix(prefix, subpath), ancestors | {owner})
                    for child, subpath in reversed(children.get(owner, ()))
                )

        entry_frameworks = {framework for module in modules for framework in module.entry_frameworks}
        detached = {router.owner for router in parameters.values() if router.framework in entry_frameworks}
        factory_owners = {owner for targets in factories.values() for owner in targets}
        detached.update(
            owner for module in modules for owner, framework in module.routers.items()
            if owner in factory_owners and framework in entry_frameworks
        )
        for owner in sorted(owners - incoming - detached):
            walk(owner)
        for owner in sorted(owners - incoming - visited):
            walk(owner, mount_unresolved=owner in detached)
        for owner in sorted(owners - visited):
            if owner not in visited:
                walk(owner, mount_unresolved=owner in detached)
        return facts
