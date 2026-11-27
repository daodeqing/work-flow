"""Proxy-free HTTP/SSE, stdio/HTTP MCP JSON-RPC 2.0, and Git CLI clients (stdlib only)."""

from __future__ import annotations

import http.client
import json
import queue
import socket
import ssl
import subprocess
import threading
import time
import urllib.error
import urllib.request
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Callable
from urllib.parse import urljoin, urlparse


class ClientError(RuntimeError):
    """Raised on transport, protocol, or subprocess communication errors."""


@dataclass
class HttpResponse:
    status: int
    headers: dict[str, str]
    body: bytes
    text: str
    json_data: Any


@dataclass
class SseEvent:
    event: str
    data: str
    id: str | None
    json_data: Any


def _safe_json_loads(text: str) -> Any:
    if not text.strip():
        return None
    try:
        return json.loads(text)
    except Exception:
        return None


class SseSubscriber:
    """Background SSE stream reader using proxy-free http.client."""

    def __init__(
        self,
        base_url: str,
        path: str = "/api/v1/events",
        headers: dict[str, str] | None = None,
        timeout: float = 10.0,
    ) -> None:
        self.base_url = base_url.rstrip("/")
        self.path = path if path.startswith("/") else f"/{path}"
        self.headers = dict(headers or {})
        self.timeout = timeout
        self._queue: queue.Queue[SseEvent] = queue.Queue()
        self.events: list[SseEvent] = []
        self._stop = threading.Event()
        self._connected = threading.Event()
        self._lock = threading.Lock()
        self._error: Exception | None = None
        self._conn: http.client.HTTPConnection | None = None
        self._resp: http.client.HTTPResponse | None = None
        self._thread: threading.Thread | None = None

    def __enter__(self) -> "SseSubscriber":
        self.start()
        return self

    def __exit__(self, exc_type: Any, exc: Any, tb: Any) -> None:
        self.close()

    def start(self) -> None:
        if self._thread is not None:
            return
        self._thread = threading.Thread(target=self._run, name="wp-sse-reader", daemon=True)
        self._thread.start()
        if not self._connected.wait(timeout=min(self.timeout, 5.0)):
            err = self._error
            self.close()
            raise ClientError(f"Timed out connecting to SSE {self.base_url}{self.path}: {err}")
        if self._error is not None:
            err = self._error
            self.close()
            raise ClientError(f"Failed connecting to SSE {self.base_url}{self.path}: {err}")

    def _run(self) -> None:
        parsed = urlparse(urljoin(self.base_url + "/", self.path.lstrip("/")))
        host = parsed.hostname or "127.0.0.1"
        port = parsed.port or (443 if parsed.scheme == "https" else 80)
        req_path = parsed.path or "/"
        if parsed.query:
            req_path = f"{req_path}?{parsed.query}"

        conn: http.client.HTTPConnection | None = None
        resp: http.client.HTTPResponse | None = None
        try:
            if parsed.scheme == "https":
                conn = http.client.HTTPSConnection(
                    host, port, timeout=self.timeout, context=ssl.create_default_context()
                )
            else:
                conn = http.client.HTTPConnection(host, port, timeout=self.timeout)
            with self._lock:
                if self._stop.is_set():
                    return
                self._conn = conn
            req_headers = {"Accept": "text/event-stream", "Cache-Control": "no-cache"}
            req_headers.update(self.headers)
            conn.request("GET", req_path, headers=req_headers)
            resp = conn.getresponse()
            with self._lock:
                self._resp = resp
                if self._stop.is_set():
                    return
            if resp.status != 200:
                body_preview = resp.read(512).decode("utf-8", errors="replace")
                self._error = ClientError(f"SSE HTTP {resp.status}: {body_preview}")
                self._connected.set()
                return
            self._connected.set()

            event_name = "message"
            event_id: str | None = None
            data_lines: list[str] = []

            while not self._stop.is_set():
                raw_line = resp.readline()
                if not raw_line:
                    break
                line = raw_line.decode("utf-8", errors="replace").rstrip("\r\n")
                if line == "":
                    if data_lines or event_id is not None or event_name != "message":
                        data_str = "\n".join(data_lines)
                        ev = SseEvent(
                            event=event_name,
                            data=data_str,
                            id=event_id,
                            json_data=_safe_json_loads(data_str),
                        )
                        self.events.append(ev)
                        self._queue.put(ev)
                    event_name = "message"
                    event_id = None
                    data_lines = []
                    continue
                if line.startswith(":"):
                    continue
                if ":" in line:
                    field_name, value = line.split(":", 1)
                    if value.startswith(" "):
                        value = value[1:]
                else:
                    field_name, value = line, ""

                if field_name == "event":
                    event_name = value
                elif field_name == "data":
                    data_lines.append(value)
                elif field_name == "id":
                    event_id = value
        except Exception as exc:
            if not self._stop.is_set():
                self._error = exc
            self._connected.set()
        finally:
            with self._lock:
                self._resp = None
                self._conn = None
            if resp is not None:
                try:
                    resp.close()
                except Exception:
                    pass
            if conn is not None:
                try:
                    conn.close()
                except Exception:
                    pass

    def wait_for(
        self,
        event_name: str | None = None,
        predicate: Callable[[SseEvent], bool] | None = None,
        timeout: float = 5.0,
    ) -> SseEvent:
        deadline = time.monotonic() + timeout
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise ClientError(
                    f"Timed out after {timeout}s waiting for SSE event={event_name!r}; "
                    f"seen={[e.event for e in self.events]}"
                )
            try:
                ev = self._queue.get(timeout=min(remaining, 0.25))
            except queue.Empty:
                if self._error is not None and not self._stop.is_set():
                    raise ClientError(f"SSE stream error: {self._error}")
                continue
            if event_name is not None and ev.event != event_name:
                continue
            if predicate is not None and not predicate(ev):
                continue
            return ev

    def close(self) -> None:
        self._stop.set()
        with self._lock:
            resp = self._resp
            conn = self._conn

        socks: list[Any] = []
        seen_ids: set[int] = set()
        if resp is not None:
            fp = getattr(resp, "fp", None)
            raw = getattr(fp, "raw", None) if fp is not None else None
            for candidate in (
                getattr(raw, "_sock", None) if raw is not None else None,
                getattr(fp, "_sock", None) if fp is not None else None,
            ):
                if candidate is not None and id(candidate) not in seen_ids:
                    seen_ids.add(id(candidate))
                    socks.append(candidate)
        if conn is not None:
            conn_sock = getattr(conn, "sock", None)
            if conn_sock is not None and id(conn_sock) not in seen_ids:
                seen_ids.add(id(conn_sock))
                socks.append(conn_sock)

        for sock in socks:
            try:
                sock.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass
            real_close = getattr(sock, "_real_close", None)
            if callable(real_close):
                try:
                    real_close()
                except OSError:
                    pass
            try:
                sock.close()
            except OSError:
                pass

        if self._thread is not None and self._thread.is_alive():
            self._thread.join(timeout=1.0)

        if self._thread is None or not self._thread.is_alive():
            if resp is not None:
                try:
                    resp.close()
                except Exception:
                    pass
            if conn is not None:
                try:
                    conn.close()
                except Exception:
                    pass


class HttpClient:
    """Proxy-free HTTP client built on urllib.request.ProxyHandler({})."""

    def __init__(
        self,
        base_url: str,
        default_bearer: str | None = None,
        timeout: float = 30.0,
    ) -> None:
        self.base_url = base_url.rstrip("/")
        self.default_bearer = default_bearer
        self.timeout = timeout
        self._opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    def request(
        self,
        method: str,
        path: str,
        *,
        json_body: Any = None,
        raw_body: bytes | None = None,
        headers: dict[str, str] | None = None,
        bearer: str | None = None,
        use_default_bearer: bool = True,
        timeout: float | None = None,
    ) -> HttpResponse:
        if path.startswith("http://") or path.startswith("https://"):
            url = path
        else:
            rel = path if path.startswith("/") else f"/{path}"
            url = f"{self.base_url}{rel}"

        req_headers: dict[str, str] = {}
        if headers:
            req_headers.update(headers)

        token = bearer if bearer is not None else (self.default_bearer if use_default_bearer else None)
        if token and not any(k.lower() == "authorization" for k in req_headers):
            req_headers["Authorization"] = f"Bearer {token}"

        payload: bytes | None = raw_body
        if json_body is not None:
            payload = json.dumps(json_body, ensure_ascii=False).encode("utf-8")
            if not any(k.lower() == "content-type" for k in req_headers):
                req_headers["Content-Type"] = "application/json"

        req = urllib.request.Request(url, data=payload, headers=req_headers, method=method.upper())
        effective_timeout = timeout if timeout is not None else self.timeout

        try:
            with self._opener.open(req, timeout=effective_timeout) as resp:
                body = resp.read()
                resp_headers = {k.lower(): v for k, v in resp.headers.items()}
                text = body.decode("utf-8", errors="replace")
                return HttpResponse(
                    status=resp.status,
                    headers=resp_headers,
                    body=body,
                    text=text,
                    json_data=_safe_json_loads(text),
                )
        except urllib.error.HTTPError as err:
            body = err.read() if err.fp is not None else b""
            resp_headers = {k.lower(): v for k, v in err.headers.items()} if err.headers else {}
            text = body.decode("utf-8", errors="replace")
            return HttpResponse(
                status=err.code,
                headers=resp_headers,
                body=body,
                text=text,
                json_data=_safe_json_loads(text),
            )
        except urllib.error.URLError as err:
            raise ClientError(f"{method.upper()} {url} failed: {err.reason}") from err
        except OSError as err:
            raise ClientError(f"{method.upper()} {url} transport error: {err}") from err

    def get(self, path: str, **kwargs: Any) -> HttpResponse:
        return self.request("GET", path, **kwargs)

    def post(self, path: str, **kwargs: Any) -> HttpResponse:
        return self.request("POST", path, **kwargs)

    def put(self, path: str, **kwargs: Any) -> HttpResponse:
        return self.request("PUT", path, **kwargs)

    def patch(self, path: str, **kwargs: Any) -> HttpResponse:
        return self.request("PATCH", path, **kwargs)

    def delete(self, path: str, **kwargs: Any) -> HttpResponse:
        return self.request("DELETE", path, **kwargs)

    def subscribe_sse(
        self,
        path: str = "/api/v1/events",
        timeout: float = 10.0,
        headers: dict[str, str] | None = None,
    ) -> SseSubscriber:
        merged_headers = dict(headers or {})
        if self.default_bearer and not any(k.lower() == "authorization" for k in merged_headers):
            merged_headers["Authorization"] = f"Bearer {self.default_bearer}"
        return SseSubscriber(self.base_url, path=path, headers=merged_headers, timeout=timeout)


class McpStdioClient:
    """Stdio JSON-RPC 2.0 MCP client with strict stdout hygiene tracking."""

    def __init__(
        self,
        command: list[str | Path],
        *,
        env: dict[str, str] | None = None,
        cwd: Path | None = None,
        timeout: float = 15.0,
    ) -> None:
        self.command = [str(x) for x in command]
        self.timeout = timeout
        self.stdout_violations: list[str] = []
        self.stderr_lines: list[str] = []
        self.notifications: list[dict[str, Any]] = []
        self._responses: dict[int | str, dict[str, Any]] = {}
        self._cond = threading.Condition()
        self._next_id = 1
        self._closed = False

        self._proc = subprocess.Popen(
            self.command,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            bufsize=0,
            env=env,
            cwd=str(cwd) if cwd else None,
        )
        self._stdout_thread = threading.Thread(
            target=self._read_stdout, name="wp-mcp-stdout", daemon=True
        )
        self._stderr_thread = threading.Thread(
            target=self._read_stderr, name="wp-mcp-stderr", daemon=True
        )
        self._stdout_thread.start()
        self._stderr_thread.start()

    def __enter__(self) -> "McpStdioClient":
        return self

    def __exit__(self, exc_type: Any, exc: Any, tb: Any) -> None:
        self.close()

    def _read_stdout(self) -> None:
        assert self._proc.stdout is not None
        try:
            while True:
                raw = self._proc.stdout.readline()
                if not raw:
                    break
                line = raw.decode("utf-8", errors="replace").rstrip("\r\n")
                if not line.strip():
                    continue
                try:
                    msg = json.loads(line)
                except Exception:
                    with self._cond:
                        self.stdout_violations.append(line)
                    continue
                if not isinstance(msg, dict):
                    with self._cond:
                        self.stdout_violations.append(line)
                    continue
                with self._cond:
                    if "id" in msg and msg["id"] is not None:
                        self._responses[msg["id"]] = msg
                    else:
                        self.notifications.append(msg)
                    self._cond.notify_all()
        finally:
            with self._cond:
                self._closed = True
                self._cond.notify_all()

    def _read_stderr(self) -> None:
        assert self._proc.stderr is not None
        while True:
            raw = self._proc.stderr.readline()
            if not raw:
                break
            line = raw.decode("utf-8", errors="replace").rstrip("\r\n")
            self.stderr_lines.append(line)

    def send_raw_line(self, line: str, expect_id: int | str | None = None, timeout: float | None = None) -> dict[str, Any] | None:
        if self._proc.stdin is None or self._proc.poll() is not None:
            raise ClientError(
                f"MCP stdio process is not running (rc={self._proc.returncode}); "
                f"stderr={self.stderr_lines[-10:]}"
            )
        payload = (line.rstrip("\r\n") + "\n").encode("utf-8")
        self._proc.stdin.write(payload)
        self._proc.stdin.flush()
        if expect_id is None:
            return None
        return self._wait_response(expect_id, timeout=timeout)

    def _wait_response(self, req_id: int | str, timeout: float | None = None) -> dict[str, Any]:
        eff_timeout = timeout if timeout is not None else self.timeout
        deadline = time.monotonic() + eff_timeout
        with self._cond:
            while req_id not in self._responses:
                if self._closed or self._proc.poll() is not None:
                    raise ClientError(
                        f"MCP stdio process exited (rc={self._proc.returncode}) before answering id={req_id}; "
                        f"stderr={self.stderr_lines[-15:]}"
                    )
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    raise ClientError(
                        f"Timed out after {eff_timeout}s waiting for MCP response id={req_id}; "
                        f"stderr={self.stderr_lines[-15:]}"
                    )
                self._cond.wait(timeout=min(remaining, 0.25))
            return self._responses.pop(req_id)

    def raw_request(
        self,
        method: str,
        params: dict[str, Any] | None = None,
        *,
        timeout: float | None = None,
    ) -> dict[str, Any]:
        req_id = self._next_id
        self._next_id += 1
        req: dict[str, Any] = {"jsonrpc": "2.0", "id": req_id, "method": method}
        if params is not None:
            req["params"] = params
        resp = self.send_raw_line(
            json.dumps(req, ensure_ascii=False),
            expect_id=req_id,
            timeout=timeout,
        )
        assert resp is not None
        return resp

    def notify(self, method: str, params: dict[str, Any] | None = None) -> None:
        req: dict[str, Any] = {"jsonrpc": "2.0", "method": method}
        if params is not None:
            req["params"] = params
        self.send_raw_line(json.dumps(req, ensure_ascii=False), expect_id=None)

    def initialize(self, client_name: str = "wp-e2e-harness", client_version: str = "1.0.0") -> dict[str, Any]:
        resp = self.raw_request(
            "initialize",
            {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": client_name, "version": client_version},
            },
        )
        if "error" in resp:
            raise ClientError(f"MCP initialize error: {resp['error']}")
        self.notify("notifications/initialized", {})
        return resp

    def list_tools(self) -> list[dict[str, Any]]:
        resp = self.raw_request("tools/list", {})
        if "error" in resp:
            raise ClientError(f"MCP tools/list error: {resp['error']}")
        return list(resp.get("result", {}).get("tools", []))

    def call_tool(self, name: str, arguments: dict[str, Any] | None = None) -> dict[str, Any]:
        return self.raw_request(
            "tools/call",
            {"name": name, "arguments": arguments or {}},
        )

    def call_tool_json(self, name: str, arguments: dict[str, Any] | None = None) -> Any:
        resp = self.call_tool(name, arguments)
        if "error" in resp:
            raise ClientError(f"MCP tools/call {name} error: {resp['error']}")
        result = resp.get("result", {})
        if result.get("isError"):
            raise ClientError(f"MCP tool {name} returned isError=True: {result}")
        content = result.get("content", [])
        if not content:
            return result
        first_text = content[0].get("text", "")
        parsed = _safe_json_loads(first_text)
        return parsed if parsed is not None else first_text

    def close(self) -> None:
        if self._proc.stdin is not None:
            try:
                self._proc.stdin.close()
            except Exception:
                pass
        if self._proc.poll() is None:
            try:
                self._proc.terminate()
                self._proc.wait(timeout=3.0)
            except Exception:
                try:
                    self._proc.kill()
                    self._proc.wait(timeout=2.0)
                except Exception:
                    pass
        for pipe in (self._proc.stdout, self._proc.stderr):
            if pipe is not None:
                try:
                    pipe.close()
                except Exception:
                    pass
        self._stdout_thread.join(timeout=1.0)
        self._stderr_thread.join(timeout=1.0)


class McpHttpClient:
    """Streamable HTTP / SSE MCP client targeting `<hub_url>/mcp`."""

    def __init__(self, base_url: str, timeout: float = 15.0) -> None:
        self.http = HttpClient(base_url, timeout=timeout)
        self.session_id: str | None = None
        self._next_id = 1

    def _parse_mcp_response(self, resp: HttpResponse) -> dict[str, Any]:
        if resp.status >= 400:
            raise ClientError(f"MCP HTTP {resp.status}: {resp.text}")
        ctype = resp.headers.get("content-type", "")
        if "text/event-stream" in ctype:
            data_buf: list[str] = []
            last_obj: dict[str, Any] | None = None
            for line in resp.text.splitlines():
                if line == "":
                    if data_buf:
                        parsed = _safe_json_loads("\n".join(data_buf))
                        if isinstance(parsed, dict):
                            last_obj = parsed
                        data_buf = []
                elif line.startswith("data:"):
                    val = line[5:]
                    if val.startswith(" "):
                        val = val[1:]
                    data_buf.append(val)
            if data_buf:
                parsed = _safe_json_loads("\n".join(data_buf))
                if isinstance(parsed, dict):
                    last_obj = parsed
            if last_obj is None:
                raise ClientError(f"Empty/unparseable SSE MCP response: {resp.text!r}")
            return last_obj

        if isinstance(resp.json_data, dict):
            return resp.json_data
        raise ClientError(f"Unexpected MCP HTTP response ({ctype}): {resp.text!r}")

    def raw_request(self, method: str, params: dict[str, Any] | None = None) -> dict[str, Any]:
        req_id = self._next_id
        self._next_id += 1
        payload: dict[str, Any] = {"jsonrpc": "2.0", "id": req_id, "method": method}
        if params is not None:
            payload["params"] = params
        headers = {
            "Content-Type": "application/json",
            "Accept": "application/json, text/event-stream",
        }
        if self.session_id:
            headers["Mcp-Session-Id"] = self.session_id
        resp = self.http.post("/mcp", json_body=payload, headers=headers)
        if "mcp-session-id" in resp.headers:
            self.session_id = resp.headers["mcp-session-id"]
        return self._parse_mcp_response(resp)

    def initialize(self) -> dict[str, Any]:
        resp = self.raw_request(
            "initialize",
            {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "wp-e2e-http", "version": "1.0.0"},
            },
        )
        if "error" in resp:
            raise ClientError(f"HTTP MCP initialize error: {resp['error']}")
        return resp

    def list_tools(self) -> list[dict[str, Any]]:
        resp = self.raw_request("tools/list", {})
        if "error" in resp:
            raise ClientError(f"HTTP MCP tools/list error: {resp['error']}")
        return list(resp.get("result", {}).get("tools", []))

    def call_tool(self, name: str, arguments: dict[str, Any] | None = None) -> dict[str, Any]:
        return self.raw_request("tools/call", {"name": name, "arguments": arguments or {}})

    def call_tool_json(self, name: str, arguments: dict[str, Any] | None = None) -> Any:
        resp = self.call_tool(name, arguments)
        if "error" in resp:
            raise ClientError(f"HTTP MCP tools/call {name} error: {resp['error']}")
        result = resp.get("result", {})
        if result.get("isError"):
            raise ClientError(f"HTTP MCP tool {name} returned isError=True: {result}")
        content = result.get("content", [])
        if not content:
            return result
        first_text = content[0].get("text", "")
        parsed = _safe_json_loads(first_text)
        return parsed if parsed is not None else first_text

    def probe_legacy_sse(self, timeout: float = 3.0) -> int:
        parsed = urlparse(self.http.base_url)
        host = parsed.hostname or "127.0.0.1"
        port = parsed.port or (443 if parsed.scheme == "https" else 80)
        conn: http.client.HTTPConnection
        if parsed.scheme == "https":
            conn = http.client.HTTPSConnection(host, port, timeout=timeout)
        else:
            conn = http.client.HTTPConnection(host, port, timeout=timeout)
        try:
            conn.request("GET", "/sse", headers={"Accept": "text/event-stream"})
            resp = conn.getresponse()
            return resp.status
        finally:
            conn.close()


class GitHelper:
    """Thin wrapper around the `git` CLI scoped to a single directory."""

    def __init__(self, repo_dir: Path) -> None:
        self.repo_dir = Path(repo_dir).resolve()

    def run(self, *args: str, check: bool = True) -> subprocess.CompletedProcess[str]:
        proc = subprocess.run(
            ["git", "-C", str(self.repo_dir), *args],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
        if check and proc.returncode != 0:
            raise ClientError(
                f"git {' '.join(args)} failed (rc={proc.returncode}): {proc.stderr.strip() or proc.stdout.strip()}"
            )
        return proc

    def init(self, branch: str = "main") -> None:
        self.run("init", "-b", branch)

    def config_user(self, name: str = "WP E2E", email: str = "e2e@local.invalid") -> None:
        self.run("config", "user.name", name)
        self.run("config", "user.email", email)

    def add_all(self) -> None:
        self.run("add", "-A")

    def commit(self, message: str) -> str:
        self.run("commit", "-m", message)
        return self.rev_parse("HEAD")

    def status_porcelain(self) -> str:
        return self.run("status", "--porcelain").stdout

    def is_dirty(self) -> bool:
        return bool(self.status_porcelain().strip())

    def rev_parse(self, ref: str = "HEAD") -> str:
        return self.run("rev-parse", ref).stdout.strip()

    def log(self, max_count: int = 10) -> list[str]:
        out = self.run("log", f"-n{max_count}", "--oneline").stdout
        return [ln for ln in out.splitlines() if ln.strip()]

    def diff(self, *args: str) -> str:
        return self.run("diff", *args).stdout
