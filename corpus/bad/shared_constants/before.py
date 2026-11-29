import os


def load_home() -> str:
    return os.environ.get("APP_HOME", "~/.app")


def resolve_pid_path(home: str | None) -> str:
    base = home or os.environ.get("APP_HOME", "~/.app")
    return f"{base}/app.pid"


def resolve_db_path(home: str | None) -> str:
    base = home or os.environ.get("APP_HOME", "~/.app")
    return f"{base}/app.db"


def run_fetch(client) -> dict:
    return client.get("/v1/rpc", timeout=30.0)


def run_push(client, payload: dict) -> dict:
    return client.post("/v1/rpc", json=payload, timeout=30.0)


def run_sync(client) -> dict:
    return client.post("/v1/rpc", json={}, timeout=30.0)


def write_secret(path: str) -> None:
    os.chmod(path, 0o600)


def write_token(path: str) -> None:
    os.chmod(path, 0o600)


def write_cert(path: str) -> None:
    os.chmod(path, 0o600)
