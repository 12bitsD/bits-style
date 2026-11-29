use std::path::Path;
use std::process::Output;

use serde_json::Value;

fn bits(args: &[&str]) -> Output {
    assert_cmd::cargo::cargo_bin_cmd!("bits")
        .args(args)
        .output()
        .expect("bits runs")
}

fn json(output: &Output) -> Value {
    assert!(output.status.success(), "stderr: {:?}", output.stderr);
    serde_json::from_slice(&output.stdout).expect("valid JSON")
}

fn scan(extension: &str, source: &str) -> Vec<Value> {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = dir.path().join(format!("sample.{extension}"));
    std::fs::write(&file, source).expect("write sample");
    let output = bits(&[
        "style",
        "report",
        file.to_str().unwrap(),
        "--format",
        "json",
    ]);
    json(&output)["results"]
        .as_array()
        .cloned()
        .expect("results array")
}

fn bcs018(results: &[Value]) -> Vec<Value> {
    results
        .iter()
        .filter(|r| r["rule_id"] == "BCS018")
        .cloned()
        .collect()
}

#[test]
fn bcs018_rejects_shared_mutable_class_attribute_as_hard_violation() {
    let bad = "class Registry:\n    items = []\n\n    def __init__(self) -> None:\n        self.name = 'r'\n\n    def add(self, item: str) -> None:\n        self.items.append(item)\n";
    let results = scan("py", bad);
    let hits = bcs018(&results);
    assert_eq!(hits.len(), 1, "expected shared mutable hit: {results:#?}");
    assert_eq!(hits[0]["severity"], "violation");
    assert!(hits[0]["message"].as_str().unwrap().contains("mutable"));
    assert!(
        hits[0]["prescription"]
            .as_str()
            .unwrap()
            .contains("__init__")
    );

    let clean = "class Registry:\n    LIMIT = 10\n\n    def __init__(self) -> None:\n        self.items: list[str] = []\n\n    def add(self, item: str) -> None:\n        self.items.append(item)\n";
    assert!(bcs018(&scan("py", clean)).is_empty());
}

#[test]
fn bcs018_flags_getter_setter_classes_but_allows_dataclasses_and_real_objects()
{
    let boilerplate = "class Account:\n    def __init__(self, name: str) -> None:\n        self._name = name\n\n    def get_name(self) -> str:\n        return self._name\n\n    def set_name(self, v: str) -> None:\n        self._name = v\n\n    def set_label(self, v: str) -> None:\n        self._name = v\n";
    let hits = bcs018(&scan("py", boilerplate));
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["severity"], "warning");

    let dataclass = "from dataclasses import dataclass\n\n@dataclass\nclass Account:\n    name: str\n    email: str\n    age: int\n";
    assert!(bcs018(&scan("py", dataclass)).is_empty());

    let rich_object = "class Account:\n    def __init__(self, balance: int) -> None:\n        self._balance = balance\n\n    @property\n    def balance(self) -> int:\n        return self._balance\n\n    def deposit(self, n: int) -> None:\n        self._balance += n\n\n    def withdraw(self, n: int) -> bool:\n        if n > self._balance:\n            return False\n        self._balance -= n\n        return True\n";
    assert!(bcs018(&scan("py", rich_object)).is_empty());
}

#[test]
fn bcs018_flags_pseudo_oo_methods_but_respects_subclass_hooks() {
    let pseudo = "class Registry:\n    def scan(self, cfg: dict, terms: list) -> list:\n        out = []\n        for t in terms:\n            if t in cfg:\n                out.append(cfg[t])\n        return out\n";
    let hits = bcs018(&scan("py", pseudo));
    assert_eq!(hits.len(), 1);
    assert!(
        hits[0]["prescription"]
            .as_str()
            .unwrap()
            .contains("function")
    );

    let hook = "class BaseClient:\n    def redirect_method(self, req: dict, resp: dict) -> str:\n        if resp['code'] == 303:\n            return 'GET'\n        return req['method']\n\nclass Client(BaseClient):\n    pass\n";
    assert!(bcs018(&scan("py", hook)).is_empty());
}

#[test]
fn bcs018_flags_constructor_side_effects_and_two_phase_init() {
    let eager = "class Client:\n    def __init__(self, url: str) -> None:\n        self.url = url\n        self.connect()\n\n    def connect(self) -> None:\n        pass\n";
    let hits = bcs018(&scan("py", eager));
    assert_eq!(hits.len(), 1);
    assert!(hits[0]["message"].as_str().unwrap().contains("constructor"));

    let two_phase = "class Client:\n    def __init__(self, url: str) -> None:\n        self.url = url\n\n    def setup(self) -> None:\n        self.ready = True\n";
    assert_eq!(bcs018(&scan("py", two_phase)).len(), 1);

    let factory = "class Client:\n    def __init__(self, url: str) -> None:\n        self.url = url\n\n    @classmethod\n    def open(cls, url: str) -> 'Client':\n        c = cls(url)\n        c.connect()\n        return c\n\n    def connect(self) -> None:\n        pass\n";
    assert!(bcs018(&scan("py", factory)).is_empty());
}

#[test]
fn bcs018_flags_external_state_surgery_and_attribute_train_wrecks() {
    let surgery = "def settle(order, now: str, amount: int) -> None:\n    order.status = 'paid'\n    order.paid_at = now\n    order.total = amount\n";
    let hits = bcs018(&scan("py", surgery));
    assert_eq!(hits.len(), 1);
    assert!(hits[0]["prescription"].as_str().unwrap().contains("Tell"));

    let dto_patch = "def patch(req, url: str) -> None:\n    req.url = url\n    req.retries = 2\n";
    assert!(bcs018(&scan("py", dto_patch)).is_empty());

    let wreck = "def load(ctx) -> None:\n    conn = ctx.app.state.db.conn\n    print(conn)\n";
    assert_eq!(bcs018(&scan("py", wreck)).len(), 1);

    let underscore_game = "def settle(order, now: str, amount: int) -> None:\n    order._status = 'paid'\n    order._paid_at = now\n    order._total = amount\n";
    assert_eq!(
        bcs018(&scan("py", underscore_game)).len(),
        1,
        "underscore prefix must not bypass feature envy detection"
    );

    let module_ctx = "def open_link(ctx) -> None:\n    ctx.ws = 1\n    ctx.ready = True\n    ctx.stopped = False\n\n\ndef close_link(ctx) -> None:\n    ctx.ws = None\n    ctx.ready = False\n    ctx.stopped = True\n\n\ndef reset_link(ctx) -> None:\n    ctx.ws = None\n    ctx.ready = False\n    ctx.stopped = False\n";
    assert!(
        bcs018(&scan("py", module_ctx)).is_empty(),
        "module-owned context container shared across >=3 functions is not feature envy"
    );
}

#[test]
fn bcs018_flags_deep_inheritance_except_exception_hierarchies() {
    let deep = "class A:\n    pass\n\nclass B(A):\n    pass\n\nclass C(B):\n    pass\n\nclass D(C):\n    pass\n";
    assert_eq!(bcs018(&scan("py", deep)).len(), 1);

    let errors = "class AppError(Exception):\n    pass\n\nclass NetError(AppError):\n    pass\n\nclass TimeoutError(NetError):\n    pass\n\nclass ReadError(TimeoutError):\n    pass\n";
    assert!(bcs018(&scan("py", errors)).is_empty());
}

#[test]
fn bcs018_supports_js_ts_classes() {
    let js = "class UserCard {\n  constructor(name) {\n    this._name = name;\n  }\n  getName() {\n    return this._name;\n  }\n  setName(v) {\n    this._name = v;\n  }\n  setLabel(v) {\n    this._name = v;\n  }\n}\n\nfunction settle(order, now, total) {\n  order.status = 'paid';\n  order.paidAt = now;\n  order.total = total;\n}\n";
    let hits = bcs018(&scan("js", js));
    assert_eq!(hits.len(), 2, "expected JS class + surgery hits: {hits:#?}");

    let ts_clean = "interface UserCard {\n  name: string;\n}\n\nclass Order {\n  status = 'open';\n  paidAt = '';\n  total = 0;\n  markPaid(now: string, total: number) {\n    this.status = 'paid';\n    this.paidAt = now;\n    this.total = total;\n  }\n}\n";
    assert!(bcs018(&scan("ts", ts_clean)).is_empty());
}

#[test]
fn bcs018_is_not_applicable_on_rust_and_go() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("a.rs"), "fn main() {}\n").unwrap();
    std::fs::write(dir.path().join("b.go"), "package main\nfunc main() {}\n")
        .unwrap();
    let out =
        bits(&["style", "report", dir.path().to_str().unwrap(), "--json"]);
    let report = json(&out);
    let na = report["coverage"]["not_applicable"].as_array().unwrap();
    assert!(na.iter().any(|v| v == "BCS018"));
    let _ = Path::new("");
}

fn bcs019(results: &[Value]) -> Vec<Value> {
    results
        .iter()
        .filter(|r| r["rule_id"] == "BCS019")
        .cloned()
        .collect()
}

#[test]
fn bcs019_flags_repeated_domain_strings_and_config_defaults() {
    let bad = "import os\n\n\ndef a() -> str:\n    return os.environ.get(\"APP_HOME\", \"~/.app\")\n\n\ndef b() -> str:\n    return os.environ.get(\"APP_HOME\", \"~/.app\")\n\n\ndef c() -> str:\n    return os.environ.get(\"APP_HOME\", \"~/.app\")\n\n\ndef run_a(client, timeout: float = 30.0):\n    return client.post(\"/v1/rpc\", timeout=timeout)\n\n\ndef run_b(client, timeout: float = 30.0):\n    return client.post(\"/v1/rpc\", timeout=timeout)\n\n\ndef run_c(client, timeout: float = 30.0):\n    return client.post(\"/v1/rpc\", timeout=timeout)\n";
    let hits = bcs019(&scan("py", bad));
    assert!(
        hits.len() >= 3,
        "expected APP_HOME, /v1/rpc, timeout hits: {hits:#?}"
    );
    assert!(hits.iter().all(|h| h["severity"] == "warning"));
    assert!(
        hits.iter()
            .any(|h| h["actual"].as_str().unwrap().contains("APP_HOME"))
    );

    let clean = "import os\n\nENV_HOME = \"APP_HOME\"\nDEFAULT_HOME = \"~/.app\"\nRPC_PATH = \"/v1/rpc\"\nDEFAULT_TIMEOUT = 30.0\n\n\ndef a() -> str:\n    return os.environ.get(ENV_HOME, DEFAULT_HOME)\n\n\ndef b() -> str:\n    return os.environ.get(ENV_HOME, DEFAULT_HOME)\n\n\ndef c() -> str:\n    return os.environ.get(ENV_HOME, DEFAULT_HOME)\n\n\ndef run_a(client, timeout: float = DEFAULT_TIMEOUT):\n    return client.post(RPC_PATH, timeout=timeout)\n\n\ndef run_b(client, timeout: float = DEFAULT_TIMEOUT):\n    return client.post(RPC_PATH, timeout=timeout)\n\n\ndef run_c(client, timeout: float = DEFAULT_TIMEOUT):\n    return client.post(RPC_PATH, timeout=timeout)\n";
    assert!(bcs019(&scan("py", clean)).is_empty());
}

#[test]
fn bcs019_ignores_schema_keys_annotations_prose_and_algorithmic_numbers() {
    let safe = "def a(params: dict) -> \"Console\":\n    \"Fetch the todo_id row and log it\"\n    if \"todo_id\" in params:\n        return params[\"todo_id\"]\n    return params.get(\"todo_id\", {\"todo_id\": None})\n\n\ndef b(params: dict):\n    return {\"todo_id\": params.get(\"todo_id\"), \"user_id\": params[\"user_id\"]}\n\n\ndef c(row: tuple):\n    x = row[12] + (60 * 60)\n    for i in range(30, 38):\n        x += i >> 3\n    return x * 1024\n\n\ndef d():\n    return (\"Failed to load user profile\", \"Failed to load user profile\", \"Failed to load user profile\")\n";
    assert!(
        bcs019(&scan("py", safe)).is_empty(),
        "schema keys, annotations, prose, and math must not trigger BCS019"
    );
}

#[test]
fn bcs019_detects_cross_file_shared_constants() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(
        dir.path().join("auth.py"),
        "import os\n\ndef check():\n    tok = os.environ.get(\"SHARED_API_TOKEN\")\n    return (401, \"UNAUTHORIZED\", tok)\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("cli.py"),
        "import os\n\ndef run():\n    tok = os.environ.get(\"SHARED_API_TOKEN\")\n    return (401, \"UNAUTHORIZED\", tok)\n",
    )
    .unwrap();
    let out =
        bits(&["style", "report", dir.path().to_str().unwrap(), "--json"]);
    let results = json(&out)["results"].as_array().cloned().unwrap();
    let hits = bcs019(&results);
    assert_eq!(
        hits.len(),
        2,
        "only SHARED_API_TOKEN in the two files should hit: {hits:#?}"
    );
    assert!(
        hits.iter().all(|h| h["actual"]
            .as_str()
            .unwrap()
            .contains("SHARED_API_TOKEN"))
    );
    assert!(
        hits.iter()
            .all(|h| h["prescription"].as_str().unwrap().contains("shared"))
    );

    std::fs::write(
        dir.path().join("front.js"),
        "export function render(st) {\n  return st.alarm_status === 'UNAUTHORIZED' ? 'EXECUTED' : 'EXECUTED';\n}\n",
    )
    .unwrap();
    let out2 =
        bits(&["style", "report", dir.path().to_str().unwrap(), "--json"]);
    let results2 = json(&out2)["results"].as_array().cloned().unwrap();
    let hits2 = bcs019(&results2);
    assert!(
        !hits2.iter().any(|h| h["file"] == "front.js"),
        "cross-language or non-env protocol strings must not trigger cross-file BCS019: {hits2:#?}"
    );
}

#[test]
fn bcs019_exempts_http_statuses_css_selectors_and_plain_extensions() {
    let safe = "def a(r):\n    return r.status_code in (200, 401, 404, 422, 503)\n\n\ndef b(r):\n    return r.status_code == 200 or r.status_code == 422\n\n\ndef c(r):\n    return r.status_code == 401\n";
    assert!(
        bcs019(&scan("py", safe)).is_empty(),
        "HTTP statuses must be exempt"
    );

    let js_ui = "export function a(doc) {\n  return doc.querySelector('#form-dialog') && doc.querySelector('[data-kind]');\n}\nexport function b(doc) {\n  return doc.querySelector('#form-dialog');\n}\nexport function c(name) {\n  return name.endsWith('.md') && name.endsWith('.txt');\n}\nexport function d(name) {\n  return name.endsWith('.md');\n}\n";
    assert!(
        bcs019(&scan("js", js_ui)).is_empty(),
        "CSS selectors and extensions must be exempt"
    );

    let fields = "export function a(q, x) {\n  return [q.find(x, 'todo_id'), q.find(x, 'event_id'), { idKey: 'todo_id' }];\n}\nexport function b(q, x) {\n  return [q.find(x, 'todo_id'), x['alarm_status'], { idKey: 'event_id' }];\n}\nexport function c(q, x) {\n  return [q.find(x, 'todo_id'), x['plain_text'], name.endsWith('.kt')];\n}\n";
    assert!(
        bcs019(&scan("js", fields)).is_empty(),
        "field-shaped names like todo_id must not force FIELD_TODO_ID constants"
    );

    let tokens = "export function a(r) {\n  if (r.err === 'invalid_json') emit('todo.set');\n  if (r.err === 'invalid_json') emit('todo.set');\n}\nexport function b(r) {\n  return r.err === 'invalid_json' && r.evt === 'todo.set';\n}\n";
    assert_eq!(
        bcs019(&scan("js", tokens)).len(),
        2,
        "error codes and protocol events must still be flagged"
    );

    let real_magic = "import os\n\ndef a(p: str) -> None:\n    os.chmod(p, 0o600)\n\ndef b(p: str) -> None:\n    os.chmod(p, 0o600)\n\ndef c(p: str) -> None:\n    os.chmod(p, 0o600)\n";
    assert_eq!(bcs019(&scan("py", real_magic)).len(), 1);
}

#[test]
fn bcs019_supports_js_ts_constants() {
    let js = "export function a() {\n  return process.env.APP_TOKEN || 'EXECUTED';\n}\nexport function b() {\n  return process.env.APP_TOKEN || 'EXECUTED';\n}\nexport function c() {\n  return process.env.APP_TOKEN || 'EXECUTED';\n}\n";
    let hits = bcs019(&scan("js", js));
    assert_eq!(hits.len(), 2, "expected APP_TOKEN and EXECUTED: {hits:#?}");

    let clean = "const ENV_TOKEN = 'APP_TOKEN';\nconst STATUS_DONE = 'EXECUTED';\nexport function a() {\n  return process.env[ENV_TOKEN] || STATUS_DONE;\n}\nexport function b() {\n  return process.env[ENV_TOKEN] || STATUS_DONE;\n}\nexport function c() {\n  return process.env[ENV_TOKEN] || STATUS_DONE;\n}\n";
    assert!(bcs019(&scan("js", clean)).is_empty());
}
