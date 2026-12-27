use std::fs;
use std::process::Command;
use crate::common::{bin, git_cmd, tempfile_dir};

#[test]
fn mcp_serves_every_analysis_tool_over_stdio() {
    use serde_json::{Value, json};
    use std::io::{BufRead, BufReader, Write};
    use std::process::Stdio;

    let tmp = tempfile_dir("mcp");
    let root = tmp.join("project");
    fs::create_dir(&root).unwrap();
    fs::write(root.join(".codemap.toml"), "[output]\nlimit = 7\n").unwrap();
    fs::write(
        root.join("server.py"),
        "from fastapi import FastAPI\napp = FastAPI()\n@app.get(\"/api/ping\")\ndef ping():\n    return {}\n",
    ).unwrap();
    fs::write(root.join("README.md"), "Call `/api/ping` from `server.py`.\n").unwrap();
    git_cmd(&root, &["init"]);
    git_cmd(&root, &["add", "."]);
    git_cmd(&root, &["commit", "-m", "Initial"]);
    fs::write(root.join("query.sql"), "SELECT id FROM orders;\n").unwrap();

    let outside = tmp.join("outside.sql");
    fs::write(&outside, "SELECT id FROM outside_project;\n").unwrap();

    let mut child = Command::new(bin())
        .args(["mcp", "--root"])
        .arg(&root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn().unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut id = 0;
    let mut request = |method: &str, params: Value| {
        id += 1;
        writeln!(input, "{}", json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).unwrap();
        let response: Value = serde_json::from_str(&output.next().unwrap().unwrap()).unwrap();
        assert_eq!(response["id"], id, "{response}");
        assert!(response.get("error").is_none(), "{response}");
        if method == "initialize" {
            writeln!(input, "{}", json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).unwrap();
        }
        response["result"].clone()
    };

    let init = request("initialize", json!({
        "protocolVersion": "2025-11-25",
        "capabilities": {},
        "clientInfo": {"name": "codemap-lint-test", "version": "1"}
    }));
    assert_eq!(init["protocolVersion"], "2025-11-25");
    assert_eq!(init["serverInfo"]["name"], "cmr");

    let listed = request("tools/list", json!({}));
    let tools = listed["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 9, "{listed}");
    let cases = [
        ("find", json!({"query": "/api/ping", "kinds": ["route"]}), vec!["--find", "/api/ping", "--kind", "route"]),
        ("outline", json!({"path": "server.py", "detail": "signatures"}), vec!["--outline", "server.py", "--detail", "signatures"]),
        ("trace", json!({"start": "/api/ping", "direction": "both"}), vec!["--trace", "/api/ping", "--direction", "both"]),
        ("diff", json!({}), vec!["--diff"]),
        ("check", json!({"min_confidence": "high"}), vec!["--check", "--min-confidence", "high"]),
        ("sql", json!({"filter": "orders"}), vec!["--sql", "orders"]),
        ("check_docs", json!({"files": ["README.md"]}), vec!["--check-docs", "README.md"]),
        ("doctor", json!({}), vec!["--doctor"]),
        ("explain_config", json!({}), vec!["--explain-config"]),
    ];
    let mut call = |name: &str, args: Value| request("tools/call", json!({"name": name, "arguments": args}));
    for (name, args, cli_flags) in cases {
        let tool = tools.iter().find(|tool| tool["name"] == name).unwrap();
        assert_eq!(tool["inputSchema"]["type"], "object", "{tool}");
        assert_eq!(tool["annotations"]["readOnlyHint"], true, "{tool}");

        let cli = Command::new(bin())
            .arg("--root").arg(&root).args(cli_flags).arg("--json")
            .output().unwrap();
        let expected: Value = serde_json::from_slice(&cli.stdout).unwrap();
        let result = call(name, args);
        assert_eq!(result["isError"], false, "{name}: {result}");
        assert_eq!(result["structuredContent"], expected, "{name}");
    }

    let invalid_ref = call("diff", json!({"git_ref": "cmr-missing-ref"}));
    assert_eq!(invalid_ref["isError"], true, "{invalid_ref}");
    assert_eq!(invalid_ref["structuredContent"]["scan_coverage"]["reason"], "invalid_git_ref");

    fs::write(root.join("query.sql"), "SELECT id FROM updated_orders;\n").unwrap();
    let updated = call("sql", json!({"filter": "updated_orders"}));
    assert_eq!(updated["structuredContent"]["total"], 1, "{updated}");

    let outside_outline = call("outline", json!({"path": "../outside.sql"}));
    assert_eq!(outside_outline["isError"], true, "{outside_outline}");
    let outside_docs = call("check_docs", json!({"files": [outside]}));
    assert_eq!(outside_docs["isError"], true, "{outside_docs}");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, root.join("linked.sql")).unwrap();
        let linked_outline = call("outline", json!({"path": "linked.sql"}));
        assert_eq!(linked_outline["isError"], true, "{linked_outline}");
        let sql = call("sql", json!({"filter": "outside_project"}));
        assert_eq!(sql["structuredContent"]["total"], 0, "{sql}");
    }
    drop(input);
    assert!(child.wait().unwrap().success());
    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn mcp_python_and_ts_tools_and_resources() {
    let tmp = tempfile_dir("mcp-tools");
    fs::write(
        tmp.join("server.py"),
        "from mcp.server.fastmcp import FastMCP\n\nmcp = FastMCP('demo')\n\n@mcp.tool()\ndef ping() -> str:\n    return 'pong'\n\n@mcp.tool(name='search_orders')\nasync def find_orders(q: str) -> list:\n    return []\n\n@mcp.resource('orders://{order_id}')\ndef get_order(order_id: str) -> str:\n    return order_id\n",
    )
    .unwrap();
    fs::write(
        tmp.join("server.ts"),
        "import { McpServer } from '@modelcontextprotocol/sdk/server/mcp.js';\nconst server = new McpServer({ name: 'demo', version: '1.0.0' });\nserver.tool('ts_lookup', () => ({ content: [] }));\nserver.registerTool('ts_register', {}, () => ({ content: [] }));\n",
    )
    .unwrap();

    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--find", "/mcp/", "--kind", "route", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let routes = body["routes"].as_array().unwrap();
    assert!(routes.iter().any(|r| r["method"] == "TOOL" && r["path"] == "/mcp/tools/ping" && r["handler"] == "ping"), "{body}");
    assert!(routes.iter().any(|r| r["method"] == "TOOL" && r["path"] == "/mcp/tools/search_orders" && r["handler"] == "find_orders"), "{body}");
    assert!(routes.iter().any(|r| r["method"] == "RESOURCE" && r["path"] == "/mcp/resources/orders://{order_id}"), "{body}");
    assert!(routes.iter().any(|r| r["method"] == "TOOL" && r["path"] == "/mcp/tools/ts_lookup"), "{body}");
    assert!(routes.iter().any(|r| r["method"] == "TOOL" && r["path"] == "/mcp/tools/ts_register"), "{body}");

    let doc_out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--doctor", "--json"])
        .output()
        .unwrap();
    let doc: serde_json::Value = serde_json::from_slice(&doc_out.stdout).unwrap();
    assert!(doc["detected_frameworks"].as_array().unwrap().iter().any(|v| v == "mcp"), "{doc}");

    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn mcp_python_bare_tool_decorator_without_parens() {
    let tmp = tempfile_dir("mcp-bare-tool");
    fs::write(
        tmp.join("server.py"),
        "from mcp.server.fastmcp import FastMCP\n\nmcp = FastMCP('demo')\n\n@mcp.tool\ndef bare_ping() -> str:\n    return 'pong'\n",
    )
    .unwrap();
    let out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--find", "/mcp/tools/bare_ping", "--kind", "route", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let body: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        body["routes"]
            .as_array()
            .is_some_and(|a| a.iter().any(|r| r["method"] == "TOOL" && r["path"] == "/mcp/tools/bare_ping")),
        "{body}"
    );
    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn mcp_python_nested_tools_and_enum_names() {
    let tmp = tempfile_dir("mcp-py-nested-enum");
    fs::write(
        tmp.join("server.py"),
        "from enum import Enum\nfrom mcp.server.mcpserver import MCPServer\n\n\
         class GitTools(str, Enum):\n    STATUS = \"git_status\"\n\n\
         def create_server():\n    server = MCPServer(\"demo\")\n\n    \
         @server.tool(name=\"fetch\")\n    def do_fetch(url: str) -> str:\n        return url\n\n    \
         @server.tool(name=GitTools.STATUS.value)\n    def status() -> str:\n        return \"ok\"\n\n    \
         return server\n",
    )
    .unwrap();

    let body: serde_json::Value = serde_json::from_slice(
        &Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--find", "/mcp/tools/", "--kind", "route", "--json"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let paths: Vec<&str> = body["routes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["path"].as_str())
        .collect();
    assert!(paths.contains(&"/mcp/tools/fetch"), "{body}");
    assert!(paths.contains(&"/mcp/tools/git_status"), "{body}");

    let outline = String::from_utf8(
        Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--outline", "server.py"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert!(outline.contains("/mcp/tools/fetch") && outline.contains("/mcp/tools/git_status"), "{outline}");
    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn mcp_fastmcp_ts_add_tool_and_add_resource() {
    let tmp = tempfile_dir("mcp-fastmcp-ts");
    fs::write(
        tmp.join("server.ts"),
        "import { FastMCP } from \"fastmcp\";\nconst server = new FastMCP({ name: \"demo\", version: \"1.0.0\" });\n\n\
         server.addTool({\n  description: \"Greet someone\",\n  execute: async ({ name }) => `hi ${name}`,\n  name: \"greet\",\n});\n\n\
         server.addResource({\n  async load() { return { text: \"ok\" }; },\n  name: \"App Logs\",\n  uri: \"file:///logs/app.log\",\n});\n",
    )
    .unwrap();

    let body: serde_json::Value = serde_json::from_slice(
        &Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--find", "/mcp/", "--kind", "route", "--json"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let paths: Vec<&str> = body["routes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["path"].as_str())
        .collect();
    assert!(paths.contains(&"/mcp/tools/greet"), "{body}");
    assert!(paths.contains(&"/mcp/resources/file:///logs/app.log"), "{body}");

    let outline = String::from_utf8(
        Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--outline", "server.ts"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert!(outline.contains("TOOL /mcp/tools/greet"), "{outline}");
    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn mcp_python_outline_includes_nested_tool_routes() {
    let tmp = tempfile_dir("mcp-py-nested-outline");
    fs::write(
        tmp.join("server.py"),
        "from mcp.server.fastmcp import FastMCP\n\n"
            .to_string()
            + "def create_server():\n"
            + "    mcp = FastMCP('demo')\n\n"
            + "    @mcp.tool(name='nested_ping')\n"
            + "    def ping() -> str:\n"
            + "        return 'pong'\n\n"
            + "    return mcp\n",
    )
    .unwrap();
    let outline = String::from_utf8(
        Command::new(bin())
            .args(["--root", tmp.to_str().unwrap(), "--outline", "server.py"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert!(outline.contains("TOOL /mcp/tools/nested_ping"), "outline missing nested MCP tool: {outline}");
    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn check_and_check_docs_emit_valid_sarif_210() {
    let tmp = tempfile_dir("sarif-output");
    fs::create_dir_all(tmp.join("templates")).unwrap();
    fs::write(
        tmp.join("app.py"),
        "from fastapi import FastAPI\napp = FastAPI()\n@app.post('/api/orders')\ndef create_order():\n    return {'ok': True}\n",
    )
    .unwrap();
    fs::write(
        tmp.join("templates/orders.html"),
        "<button hx-get=\"/api/orders\">Create</button>\n",
    )
    .unwrap();
    fs::write(tmp.join("AGENTS.md"), "Check `src/missing_file.rs`.\n").unwrap();

    let check_out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check", "--format", "sarif"])
        .output()
        .unwrap();
    assert_eq!(check_out.status.code(), Some(1));
    let sarif: serde_json::Value = serde_json::from_slice(&check_out.stdout).unwrap();
    assert_eq!(sarif["version"], "2.1.0");
    assert_eq!(sarif["runs"][0]["tool"]["driver"]["name"], "codemap-lint");
    let results = sarif["runs"][0]["results"].as_array().unwrap();
    assert!(
        results.iter().any(|r| {
            r["ruleId"] == "method_mismatches"
                && r["level"] == "error"
                && r["locations"][0]["physicalLocation"]["artifactLocation"]["uri"] == "templates/orders.html"
                && r["locations"][0]["physicalLocation"]["region"]["startLine"] == 1
        }),
        "missing expected SARIF method_mismatches result: {sarif}"
    );

    let docs_out = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check-docs", "--format", "sarif"])
        .output()
        .unwrap();
    assert_eq!(docs_out.status.code(), Some(1));
    let docs_sarif: serde_json::Value = serde_json::from_slice(&docs_out.stdout).unwrap();
    assert_eq!(docs_sarif["version"], "2.1.0");
    let doc_results = docs_sarif["runs"][0]["results"].as_array().unwrap();
    assert!(
        doc_results.iter().any(|r| {
            r["ruleId"] == "doc_issues"
                && r["locations"][0]["physicalLocation"]["artifactLocation"]["uri"] == "AGENTS.md"
                && r["locations"][0]["physicalLocation"]["region"]["startLine"] == 1
        }),
        "missing expected SARIF doc_issues result: {docs_sarif}"
    );

    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn check_docs_v2_verifies_agent_doc_interop_and_size_limit() {
    let tmp = tempfile_dir("check-docs-v2");
    fs::write(tmp.join("AGENTS.md"), "# Agent Rules\nKeep edits focused.\n").unwrap();
    fs::write(tmp.join("CLAUDE.md"), "# Claude Rules\nCopied instructions.\n").unwrap();

    // Unlinked AGENTS.md + CLAUDE.md warns with exit 0 by default.
    let warn = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check-docs"])
        .output()
        .unwrap();
    assert_eq!(warn.status.code(), Some(0));
    let warn_text = String::from_utf8(warn.stdout).unwrap();
    assert!(warn_text.contains("[agent-docs] CLAUDE.md:"), "missing agent-docs warning: {warn_text}");
    assert!(warn_text.contains("without symlink or @AGENTS.md"), "{warn_text}");

    // --strict turns agent_doc_issues into exit 1.
    let strict_fail = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check-docs", "--strict", "--json"])
        .output()
        .unwrap();
    assert_eq!(strict_fail.status.code(), Some(1));
    let body: serde_json::Value = serde_json::from_slice(&strict_fail.stdout).unwrap();
    assert!(
        body["agent_doc_issues"].as_array().is_some_and(|a| a.iter().any(|i| i["kind"] == "unlinked_agent_docs")),
        "missing unlinked_agent_docs JSON: {body}"
    );

    // Linking CLAUDE.md with @AGENTS.md clears the interop warning.
    fs::write(tmp.join("CLAUDE.md"), "@AGENTS.md\n").unwrap();
    let linked_ok = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check-docs", "--strict", "--json"])
        .output()
        .unwrap();
    assert_eq!(linked_ok.status.code(), Some(0), "stdout: {}", String::from_utf8_lossy(&linked_ok.stdout));
    let ok_body: serde_json::Value = serde_json::from_slice(&linked_ok.stdout).unwrap();
    assert!(ok_body.get("agent_doc_issues").is_none(), "expected no agent_doc_issues: {ok_body}");

    // AGENTS.md exceeding 32 KiB triggers size_limit warning (exit 0 default, exit 1 --strict).
    fs::write(tmp.join("AGENTS.md"), "a".repeat(33 * 1024)).unwrap();
    let big_warn = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check-docs"])
        .output()
        .unwrap();
    assert_eq!(big_warn.status.code(), Some(0));
    let big_text = String::from_utf8(big_warn.stdout).unwrap();
    assert!(big_text.contains("exceeds 32 KiB"), "missing size limit warning: {big_text}");

    let big_strict = Command::new(bin())
        .args(["--root", tmp.to_str().unwrap(), "--check-docs", "--strict", "--json"])
        .output()
        .unwrap();
    assert_eq!(big_strict.status.code(), Some(1));
    let big_body: serde_json::Value = serde_json::from_slice(&big_strict.stdout).unwrap();
    assert!(
        big_body["agent_doc_issues"].as_array().is_some_and(|a| a.iter().any(|i| i["kind"] == "size_limit")),
        "missing size_limit JSON: {big_body}"
    );

    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn generate_baseline_and_ratchet_new_issues() {
    let tmp = tempfile_dir("baseline-ratchet");
    fs::create_dir_all(tmp.join("templates")).unwrap();
    fs::write(
        tmp.join("app.py"),
        "from fastapi import FastAPI\napp = FastAPI()\n@app.post('/api/orders')\ndef create_order():\n    return {'ok': True}\n",
    )
    .unwrap();
    fs::write(
        tmp.join("templates/orders.html"),
        "<button hx-get=\"/api/orders\">Create</button>\n<button hx-post=\"/api/legacy-missing\">Old</button>\n",
    )
    .unwrap();
    let baseline_path = tmp.join(".codemap-baseline.toml");

    let gen_out = Command::new(bin())
        .args([
            "--root",
            tmp.to_str().unwrap(),
            "--check",
            "--generate-baseline",
            baseline_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(gen_out.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&gen_out.stderr));
    let base_text = fs::read_to_string(&baseline_path).unwrap();
    assert!(base_text.contains("[baseline]"), "baseline missing header: {base_text}");
    assert!(base_text.contains("GET /api/orders"), "baseline missing method mismatch: {base_text}");
    assert!(base_text.contains("/api/legacy-missing"), "baseline missing unmapped fetch: {base_text}");

    // Existing issues are suppressed by baseline.
    let ok = Command::new(bin())
        .args([
            "--root",
            tmp.to_str().unwrap(),
            "--check",
            "--baseline",
            baseline_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(ok.status.code(), Some(0), "stdout: {}", String::from_utf8_lossy(&ok.stdout));

    // A newly introduced broken route still fails and reports only the new issue.
    fs::write(
        tmp.join("templates/orders.html"),
        "<button hx-get=\"/api/orders\">Create</button>\n<button hx-post=\"/api/legacy-missing\">Old</button>\n<button hx-delete=\"/api/new-broken\">New</button>\n",
    )
    .unwrap();
    let fail = Command::new(bin())
        .args([
            "--root",
            tmp.to_str().unwrap(),
            "--check",
            "--baseline",
            baseline_path.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();
    assert_eq!(fail.status.code(), Some(1));
    let body: serde_json::Value = serde_json::from_slice(&fail.stdout).unwrap();
    assert!(body.get("method_mismatches").is_none(), "baselined mismatch should be suppressed: {body}");
    let unmapped = body["unmapped_fetches"].as_array().unwrap();
    assert_eq!(unmapped.len(), 1, "expected only new unmapped fetch: {body}");
    assert_eq!(unmapped[0]["raw"], "/api/new-broken");

    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn mcp_lean_exposes_five_core_tools_and_rejects_flag_without_mcp() {
    use serde_json::{Value, json};
    use std::io::{BufRead, BufReader, Write};
    use std::process::Stdio;

    let bad = Command::new(bin()).args(["--lean", "--check"]).output().unwrap();
    assert_eq!(bad.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&bad.stderr).contains("--lean requires mcp"),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&bad.stderr)
    );

    let tmp = tempfile_dir("mcp-lean");
    fs::write(
        tmp.join("server.py"),
        "from fastapi import FastAPI\napp = FastAPI()\n@app.get('/api/ping')\ndef ping():\n    return {}\n",
    )
    .unwrap();

    let mut child = Command::new(bin())
        .args(["mcp", "--lean", "--root"])
        .arg(&tmp)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap()).lines();

    writeln!(
        input,
        "{}",
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "codemap-lint-test", "version": "1"}
            }
        })
    )
    .unwrap();
    let init: Value = serde_json::from_str(&output.next().unwrap().unwrap()).unwrap();
    assert!(init.get("error").is_none(), "{init}");
    writeln!(input, "{}", json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).unwrap();

    writeln!(input, "{}", json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}})).unwrap();
    let listed: Value = serde_json::from_str(&output.next().unwrap().unwrap()).unwrap();
    let tools = listed["result"]["tools"].as_array().unwrap();
    let mut names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    names.sort();
    assert_eq!(names, vec!["check", "check_docs", "diff", "find", "trace"]);
    for tool in tools {
        assert_eq!(tool["annotations"]["readOnlyHint"], true, "tool missing readOnlyHint: {tool}");
    }

    drop(input);
    let _ = child.wait();
    fs::remove_dir_all(tmp).unwrap();
}


#[test]
fn mcp_help_prints_subcommand_help_not_root_cli_help() {
    let out = Command::new(bin()).args(["mcp", "--help"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("--lean"), "expected --lean in mcp help: {stdout}");
    assert!(stdout.contains("--root"), "expected --root in mcp help: {stdout}");
    assert!(!stdout.contains("--check-docs"), "unexpected root flag in mcp help: {stdout}");
}
