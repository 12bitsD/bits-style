import os

ENV_APP_HOME = "APP_HOME"
DEFAULT_HOME = "~/.app"
RPC_PATH = "/v1/rpc"
DEFAULT_TIMEOUT_SECONDS = 30.0
SECRET_FILE_MODE = 0o600


def load_home() -> str:
    return os.environ.get(ENV_APP_HOME, DEFAULT_HOME)


def resolve_pid_path(home: str | None) -> str:
    base = home or os.environ.get(ENV_APP_HOME, DEFAULT_HOME)
    return f"{base}/app.pid"


def resolve_db_path(home: str | None) -> str:
    base = home or os.environ.get(ENV_APP_HOME, DEFAULT_HOME)
    return f"{base}/app.db"


def run_fetch(client) -> dict:
    return client.get(RPC_PATH, timeout=DEFAULT_TIMEOUT_SECONDS)


def run_push(client, payload: dict) -> dict:
    return client.post(
        RPC_PATH, json=payload, timeout=DEFAULT_TIMEOUT_SECONDS
    )


def run_sync(client) -> dict:
    return client.post(RPC_PATH, json={}, timeout=DEFAULT_TIMEOUT_SECONDS)


def write_secret(path: str) -> None:
    os.chmod(path, SECRET_FILE_MODE)


def write_token(path: str) -> None:
    os.chmod(path, SECRET_FILE_MODE)


def write_cert(path: str) -> None:
    os.chmod(path, SECRET_FILE_MODE)
