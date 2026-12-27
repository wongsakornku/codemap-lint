#!/usr/bin/env python3
"""Check CLI behavior against pinned snapshots of four local research projects."""

import argparse
import json
import os
import subprocess
import sys
import tempfile
from dataclasses import dataclass
from pathlib import Path
from typing import Any


@dataclass(frozen=True)
class Project:
    checkout: str
    upstream: str
    commit: str
    subtree: str = ""


FIBER = Project("go/fiber-recipes", "gofiber/recipes", "072ab9d7e4d968d17e41a59e37241e6195cff856", "openapi")
FASTMCP = Project("mcp/fastmcp-ts", "punkpeye/fastmcp", "f8195504c84ac58fcd7a50bc19099beecf4a7920")
TAXONOMY = Project("nextjs/taxonomy", "shadcn-ui/taxonomy", "298a8857c7128a0d121e7f699dfd729f23b3966d")
PETCLINIC = Project(
    "java-kotlin/spring-petclinic-kotlin",
    "spring-petclinic/spring-petclinic-kotlin",
    "a2a84574c73051783dbe6ef8dc02490a47ebc0c0",
)


def export_project(corpus: Path, project: Project, dest: Path) -> None:
    checkout = corpus / project.checkout
    if not checkout.is_dir():
        raise RuntimeError(f"Missing research checkout {checkout} (https://github.com/{project.upstream})")

    revision = f"{project.commit}:{project.subtree}" if project.subtree else project.commit
    dest.mkdir()
    with tempfile.TemporaryFile() as archive:
        result = subprocess.run(
            ["git", "-C", str(checkout), "archive", "--format=tar", revision],
            stdout=archive,
            stderr=subprocess.PIPE,
            text=True,
        )
        if result.returncode:
            raise RuntimeError(
                f"Cannot export pinned revision {revision} from {checkout}. "
                f"Ensure commit {project.commit} is available from "
                f"https://github.com/{project.upstream}.\n{result.stderr.strip()}"
            )
        archive.seek(0)
        subprocess.run(["tar", "-xf", "-", "-C", str(dest)], stdin=archive, check=True)


def find(binary: Path, root: Path, query: str, kind: str, *flags: str) -> dict[str, Any]:
    result = subprocess.run(
        [binary, "--root", root, "--find", query, "--kind", kind, "--json", "--all", *flags],
        capture_output=True,
        text=True,
        timeout=60,
    )
    if result.returncode:
        raise RuntimeError(f"{root.name}: --find {query} exited {result.returncode}\n{result.stderr.strip()}")
    try:
        report = json.loads(result.stdout)
    except ValueError as exc:
        raise RuntimeError(f"{root.name}: --find {query} returned invalid JSON") from exc
    if not isinstance(report, dict):
        raise RuntimeError(f"{root.name}: --find {query} did not return a JSON object")
    return report


def has_route(report: dict[str, Any], method: str, path: str, file: str) -> bool:
    return any(
        route["method"] == method and route["path"] == path and route["file"] == file
        for route in report.get("routes", [])
    )


def check(description: str, passed: bool, report: dict[str, Any]) -> int:
    if passed:
        print(f"PASS {description}")
        return 0
    print(f"FAIL {description}\n{json.dumps(report, ensure_ascii=False)}", file=sys.stderr)
    return 1


def build_binary(root: Path, target: Path) -> Path:
    result = subprocess.run(
        [
            "cargo",
            "build",
            "--locked",
            "--bin",
            "codemap-lint",
            "--target-dir",
            target,
            "--message-format=json-render-diagnostics",
        ],
        cwd=root,
        stdout=subprocess.PIPE,
        text=True,
        check=True,
    )
    for line in result.stdout.splitlines():
        event = json.loads(line)
        if (
            event.get("reason") == "compiler-artifact"
            and event.get("executable")
            and event["target"]["name"] == "codemap-lint"
        ):
            return Path(event["executable"])
    raise RuntimeError("Cargo did not report the built codemap-lint executable")


def run_suite(binary: Path, snapshots: dict[Project, Path]) -> int:
    # Include both paths in the query so an unprefixed registration can be detected.
    books = find(binary, snapshots[FIBER], "/books", "route")
    users = find(binary, snapshots[FASTMCP], "/api/users", "route")
    auth = find(binary, snapshots[TAXONOMY], "authOptions", "definition", "--exact")
    pet_path = "/owners/{ownerId}/pets/new"
    pet_file = "src/main/kotlin/org/springframework/samples/petclinic/owner/PetController.kt"
    pets = find(binary, snapshots[PETCLINIC], pet_path, "route")

    failures = check("Fiber finds GET /v1/books", has_route(books, "GET", "/v1/books", "routes/routes.go"), books)
    failures += check(
        "Fiber has no unprefixed GET /books in routes/routes.go",
        not has_route(books, "GET", "/books", "routes/routes.go"),
        books,
    )
    failures += check(
        "FastMCP finds GET /api/users",
        has_route(users, "GET", "/api/users", "src/examples/custom-routes.ts"),
        users,
    )
    failures += check(
        "Taxonomy finds the authOptions definition in lib/auth.ts",
        any(
            row["name"] == "authOptions" and row["file"] == "lib/auth.ts"
            for row in auth.get("js", {}).get("definitions", [])
        ),
        auth,
    )
    for method in ("GET", "POST"):
        failures += check(f"Petclinic finds {method} {pet_path}", has_route(pets, method, pet_path, pet_file), pets)
    return int(failures != 0)


def main() -> int:
    root = Path(__file__).resolve().parents[1]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--corpus",
        type=Path,
        default=Path(os.environ.get("CODEMAP_RESEARCH_ROOT", root.parent / "Research" / "codemap")),
        help="Directory containing the research checkouts",
    )
    parser.add_argument("--target-dir", type=Path, default=root / "target", help="Cargo build directory")
    parser.add_argument("--bin", type=Path, help="Use an already-built binary")
    args = parser.parse_args()

    try:
        with tempfile.TemporaryDirectory(prefix="codemap-research-") as workspace:
            corpus = args.corpus.resolve()
            snapshots = {}
            for project in (FIBER, FASTMCP, TAXONOMY, PETCLINIC):
                dest = Path(workspace) / Path(project.checkout).name
                export_project(corpus, project, dest)
                snapshots[project] = dest
            binary = args.bin or build_binary(root, args.target_dir.resolve())
            return run_suite(binary.resolve(), snapshots)
    except (OSError, RuntimeError, ValueError, subprocess.SubprocessError) as exc:
        print(f"Research regression suite failed: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
