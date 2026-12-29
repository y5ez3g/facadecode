"""The flower suite's model gateway (FW-253): one route per seat, every request metered.

The controller writes one JSON line with the upstreams, the model and the request cap (`anthropic`
a base URL as ANTHROPIC_BASE_URL takes it, `openai` one that ends with its version), then reads
one JSON line per event from stdout: `ready` with the port, a row per request, and `halt` when the
round stops at the cap or at a provider's rate limit. `seal` on stdin refuses new requests; the end
of stdin ends the gateway. Only this process reads the provider key: from the variable
FACADE_FLOWER_KEY when it is set, or else from the file the variable FACADE_FLOWER_KEY_FILE names.
Nothing it writes holds the key, a header or a body.
"""

import datetime
import http.client
import http.server
import json
import os
import re
import socket
import sys
import threading
import urllib.parse


KEY = "FACADE_FLOWER_KEY"
KEY_FILE = "FACADE_FLOWER_KEY_FILE"
ROUTES = {
    "claude": ("anthropic", "messages", "messages/count_tokens", "models"),
    "codex": ("openai", "responses", "models"),
    "opencode": ("openai", "chat/completions", "models"),
    "pi": ("openai", "chat/completions", "models"),
}
END_EVENTS = {
    "claude": "message_stop",
    "codex": "response.completed",
    "opencode": "[DONE]",
    "pi": "[DONE]",
}
OUTPUT_LIMITS = ("max_output_tokens", "max_tokens", "max_completion_tokens")
LIMIT_CODES = {"ratelimiterror", "ratelimitexceeded", "toomanyrequests", "insufficientquota"}
BLOCK_CODES = {"accessdenied", "arrearage", "accountdisabled", "apikeydisabled", "permissionerror"}
MISSING_CODES = {"modelnotfound", "modelnotexist", "invalidmodel"}


def now():
    return datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="milliseconds")


def error_kind(payload):
    if not isinstance(payload, dict):
        return None
    if isinstance(payload.get("response"), dict):
        payload = payload["response"]
    if isinstance(payload.get("error"), dict):
        payload = payload["error"]
    for field in ("code", "type", "status"):
        raw = payload.get(field)
        if raw == 429:
            return "provider_rate_limit"
        if isinstance(raw, str):
            code = re.sub(r"[^a-z0-9]", "", raw.lower())
            if code in LIMIT_CODES or code.startswith("throttling"):
                return "provider_rate_limit"
            if code in BLOCK_CODES or code.endswith("accessdenied"):
                return "provider_blocked"
            if code in MISSING_CODES:
                return "model_unavailable"
    return None


class Stream:
    def __init__(self, profile):
        self.end_event = END_EVENTS[profile]
        self.buffer = bytearray()
        self.event = b""
        self.data = []
        self.complete = False
        self.failed = False
        self.invalid = False
        self.incomplete = False
        self.client_closed = False
        self.halt = None
        self.end_reason = None
        self.output_tokens = None
        self.reasoning_tokens = None

    def feed(self, chunk):
        self.buffer.extend(chunk)
        while (index := self.buffer.find(b"\n")) >= 0:
            line = bytes(self.buffer[:index]).rstrip(b"\r")
            del self.buffer[:index + 1]
            if not line:
                self.frame()
            elif line.startswith(b"event:"):
                self.event = line[6:].lstrip(b" ")
            elif line.startswith(b"data:"):
                self.data.append(line[5:].lstrip(b" "))

    def frame(self):
        data = b"\n".join(self.data)
        event = self.event.decode("ascii", errors="replace")
        self.event, self.data = b"", []
        if not data:
            return
        if data == b"[DONE]":
            self.complete |= self.end_event == "[DONE]"
            return
        try:
            payload = json.loads(data)
        except (ValueError, UnicodeError):
            self.invalid = True
            return
        if not isinstance(payload, dict):
            self.invalid = True
            return
        kind = payload.get("type", event)
        self.complete |= kind == self.end_event
        self.read_end(kind, payload)
        if kind == "response.incomplete":
            self.incomplete = True
        elif kind in ("error", "response.failed") or payload.get("error"):
            self.failed = True
            self.halt = self.halt or error_kind(payload)

    def read_end(self, kind, payload):
        """The provider's end reason and output tokens, where its events carry them: a Responses
        status or incomplete reason, an Anthropic stop_reason, a Chat Completions finish_reason."""
        response = payload.get("response") if isinstance(payload.get("response"), dict) else {}
        if kind == "response.completed":
            self.end_reason = "completed"
        elif kind == "response.incomplete":
            details = response.get("incomplete_details") or {}
            self.end_reason = details.get("reason") or "unknown"
        delta = payload.get("delta")
        if isinstance(delta, dict) and delta.get("stop_reason"):
            self.end_reason = delta["stop_reason"]
        for choice in payload.get("choices") or []:
            if isinstance(choice, dict) and choice.get("finish_reason"):
                self.end_reason = choice["finish_reason"]
        usage = response.get("usage") or payload.get("usage")
        if isinstance(usage, dict):
            output = usage.get("output_tokens", usage.get("completion_tokens"))
            if isinstance(output, int):
                self.output_tokens = output
            details = usage.get("output_tokens_details") or usage.get("completion_tokens_details")
            if isinstance(details, dict) and isinstance(details.get("reasoning_tokens"), int):
                self.reasoning_tokens = details["reasoning_tokens"]

    def outcome(self):
        """How the stream ended: its end event, the provider's incomplete reply, an error event,
        data that is not JSON, the CLI closing the connection first, or no end at all."""
        if self.halt:
            return self.halt
        if self.failed:
            return "stream_error"
        if self.invalid:
            return "invalid_stream"
        if self.incomplete:
            return "incomplete"
        if self.complete:
            return "complete"
        return "client_closed" if self.client_closed else "stream_interrupted"


class Meter:
    def __init__(self, cap, emit):
        self.cap = cap
        self.emit = emit
        self.lock = threading.Lock()
        self.attempts = 0
        self.issued = 0
        self.active = {}
        self.sealed = False
        self.reason = None

    def begin(self, connection):
        with self.lock:
            self.attempts += 1
            number = self.attempts
            if self.reason or self.sealed:
                return number, self.reason or "round_ended", len(self.active)
            if self.issued == self.cap:
                self.reason = "request_cap"
                self.emit({"event": "halt", "reason": self.reason})
                return number, self.reason, len(self.active)
            self.issued += 1
            self.active[number] = connection
            return number, None, len(self.active)

    def finish(self, number):
        with self.lock:
            self.active.pop(number, None)
            return len(self.active)

    def cancel(self, reason=None):
        with self.lock:
            if reason and self.reason is None:
                self.reason = reason
                self.emit({"event": "halt", "reason": reason})
            self.sealed = True
            active = list(self.active.values())
        for connection in active:
            if connection.sock is not None:
                try:
                    connection.sock.shutdown(socket.SHUT_RDWR)
                except OSError:
                    pass

    def seal(self):
        with self.lock:
            self.sealed = True


class Server(http.server.ThreadingHTTPServer):
    # Finish active request records after cancellation and before the controller reads the summary.
    daemon_threads = False

    def handle_error(self, request, address):
        # HTTP and TLS failures can contain header values or upstream response bodies.
        pass


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def setup(self):
        super().setup()
        self.connection.settimeout(10)

    def log_message(self, *_):
        pass

    def reject(self, status, reason):
        data = json.dumps({"error": {"type": reason}}).encode()
        self.send_response_only(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.close_connection = True
        self.wfile.write(data)

    def do_GET(self):
        self.forward()

    def do_POST(self):
        self.forward()

    def record_tools(self, seat, profile, payload):
        """Writes the tools a request offers the model, as the CLI sent them, the first time the
        CLI sends that list of names. The CLI's first such row also holds the whole request, which
        shows what else the model reads about its tools, such as tools it can load later."""
        tools = payload.get("tools")
        if not isinstance(tools, list):
            return
        names = [tool_name(tool) for tool in tools]
        with self.server.tool_lock:
            if (profile, tuple(names)) in self.server.tool_lists:
                return
            first = all(seen != profile for seen, _ in self.server.tool_lists)
            self.server.tool_lists.add((profile, tuple(names)))
        row = {"event": "tools", "seat": seat, "profile": profile, "at": now(), "names": names,
               "tools": tools}
        if first:
            row["request"] = payload
        self.server.meter.emit(row)

    def forward(self):
        local = urllib.parse.urlsplit(self.path)
        route = re.fullmatch(r"/(seat-[0-9]+)/([a-z]+)/v1/(.+)", local.path)
        if not route or route[2] not in ROUTES:
            self.reject(404, "flower_route")
            return
        seat, profile, operation = route.groups()
        target, *operations = ROUTES[profile]
        method = "GET" if operation == "models" else "POST"
        if operation not in operations or self.command != method:
            self.reject(404, "flower_route")
            return
        row = {"event": "request", "seat": seat, "profile": profile, "operation": operation,
               "started_at": now(), "status": None, "in_flight_at_start": None,
               "sse_complete": None, "forwarded": False}
        try:
            size = int(self.headers.get("Content-Length", "0"))
            if not 0 <= size <= 16 * 1024 * 1024:
                raise ValueError()
            body = self.rfile.read(size)
            payload = json.loads(body) if method == "POST" else {}
            if not isinstance(payload, dict):
                raise ValueError()
        except (OSError, ValueError, UnicodeError):
            row["outcome"] = "invalid_request"
            self.server.meter.emit(row)
            self.reject(400, "invalid_request")
            return
        if method == "POST" and payload.get("model") != self.server.model:
            row["outcome"] = "unexpected_model"
            self.server.meter.emit(row)
            self.reject(400, "unexpected_model")
            return
        if method == "POST":
            row["output_limit"] = next(
                ({field: payload[field]} for field in OUTPUT_LIMITS if field in payload), None)
            self.record_tools(seat, profile, payload)
        upstream = self.server.upstreams[target]
        connection_class = http.client.HTTPSConnection if upstream.scheme == "https" else http.client.HTTPConnection
        connection = connection_class(upstream.hostname, upstream.port, timeout=40)
        number, refused, in_flight = self.server.meter.begin(connection)
        row.update(request=number, in_flight_at_start=in_flight)
        if refused:
            row.update(outcome=refused, local_status=503, finished_at=now())
            self.server.meter.emit(row)
            self.reject(503, refused)
            return
        try:
            headers = {"Accept-Encoding": "identity", "Authorization": "Bearer " + self.server.key}
            if target == "anthropic":
                headers["x-api-key"] = self.server.key
            for name in ("Content-Type", "Accept", "anthropic-version", "anthropic-beta"):
                if name in self.headers:
                    headers[name] = self.headers[name]
            # `anthropic` is a base as ANTHROPIC_BASE_URL takes it; `openai` ends with its version.
            version = "/v1/" if target == "anthropic" else "/"
            path = upstream.path.rstrip("/") + version + operation
            connection.connect()
            # A provider stop may have happened while the socket was connecting.
            if self.server.meter.reason not in (None, "request_cap"):
                row["outcome"] = "cancelled"
                self.reject(503, "cancelled")
                return
            row["forwarded"] = True
            connection.request(method, path, body if method == "POST" else None, headers)
            reply = connection.getresponse()
            row["status"] = reply.status
            if reply.status == 429:
                self.server.meter.cancel("provider_rate_limit")
            elif reply.status in (401, 403):
                self.server.meter.cancel("provider_blocked")
            content_type = reply.headers.get("Content-Type", "")
            if "text/event-stream" in content_type.lower():
                stream = Stream(profile)
                row.update(sse_complete=False, outcome="stream_interrupted")
                try:
                    self.proxy_stream(reply, content_type, stream)
                finally:
                    row["outcome"] = stream.outcome()
                    row["sse_complete"] = row["outcome"] == "complete"
                    for name in ("end_reason", "output_tokens", "reasoning_tokens"):
                        if getattr(stream, name) is not None:
                            row[name] = getattr(stream, name)
            elif reply.status in (401, 403, 429):
                row["outcome"] = self.server.meter.reason
                self.reject(reply.status, self.server.meter.reason)
            else:
                data = reply.read()
                row["outcome"] = "complete" if 200 <= reply.status < 300 else "http_error"
                if reply.status >= 400:
                    try:
                        error = error_kind(json.loads(data))
                    except (ValueError, UnicodeError):
                        error = None
                    if error:
                        row["outcome"] = error
                        if error != "model_unavailable":
                            self.server.meter.cancel(error)
                self.reply_headers(reply.status, content_type)
                self.wfile.write(data)
        except (OSError, http.client.HTTPException):
            row.setdefault("outcome", "transport_error")
            # Close a partially written stream. A second status line would corrupt it.
            self.close_connection = True
        finally:
            connection.close()
            row.update(finished_at=now(), in_flight_at_end=self.server.meter.finish(number))
            self.server.meter.emit(row)

    def reply_headers(self, status, content_type):
        self.send_response_only(status)
        if content_type:
            self.send_header("Content-Type", content_type)
        self.send_header("Connection", "close")
        self.end_headers()
        self.close_connection = True

    def proxy_stream(self, reply, content_type, stream):
        self.reply_headers(reply.status, content_type)
        while data := reply.read1(65536):
            stream.feed(data)
            if stream.halt and stream.halt != "model_unavailable":
                self.server.meter.cancel(stream.halt)
            try:
                self.wfile.write(data)
            except OSError:
                # The CLI closed the connection before the stream ended.
                stream.client_closed = True
                raise
            if stream.halt and stream.halt != "model_unavailable":
                break


class StartError(Exception):
    pass


def tool_name(tool):
    """A tool's name in any of the three APIs; a provider's own tool, such as web search, by its
    type."""
    if not isinstance(tool, dict):
        return "?"
    function = tool.get("function") if isinstance(tool.get("function"), dict) else {}
    return str(tool.get("name") or function.get("name") or tool.get("type") or "?")


def make_server(config, key, emit):
    upstreams = {name: urllib.parse.urlsplit(config[name]) for name in ("anthropic", "openai")}
    for target in upstreams.values():
        # The key goes in plain text only to this machine, as to a test's fake upstream.
        plain = target.scheme == "http" and target.hostname == "127.0.0.1"
        if (
            (target.scheme != "https" and not plain)
            or not target.hostname or target.username or target.password or target.query or target.fragment
        ):
            raise StartError("invalid_upstream")
    if not isinstance(config["request_cap"], int) or config["request_cap"] < 1:
        raise StartError("invalid_request_cap")
    server = Server(("127.0.0.1", 0), Handler)
    server.upstreams = upstreams
    server.key = key
    server.model = config["model"]
    server.meter = Meter(config["request_cap"], emit)
    server.tool_lock = threading.Lock()
    server.tool_lists = set()
    return server


def read_key():
    # Once set, the variable is the key: empty or invalid, it is refused, not replaced by the file.
    key = os.environ.get(KEY)
    if key is not None:
        key = key.strip()
        if not valid_key(key):
            raise StartError("key_variable_invalid")
        return key
    path = os.environ.get(KEY_FILE)
    if not path:
        raise StartError("key_file_variable_missing")
    try:
        with open(path, encoding="utf-8") as source:
            key = source.read(8192).strip()
    except (OSError, ValueError):
        raise StartError("key_file_unreadable") from None
    if not valid_key(key):
        raise StartError("key_file_invalid")
    return key


def valid_key(key):
    return bool(key) and all(33 <= ord(char) <= 126 for char in key)


def main():
    try:
        config = json.loads(sys.stdin.readline())
        key = read_key()
    except ValueError:
        raise StartError("invalid_config") from None
    output = threading.Lock()

    def emit(row):
        with output:
            print(json.dumps(row, separators=(",", ":")), flush=True)

    with make_server(config, key, emit) as server:
        def control():
            for command in sys.stdin:
                if command.strip() == "seal":
                    server.meter.seal()
            server.meter.cancel()
            server.shutdown()

        emit({"event": "ready", "port": server.server_port})
        threading.Thread(target=control, daemon=True).start()
        server.serve_forever(poll_interval=0.1)


if __name__ == "__main__":
    try:
        main()
    except StartError as error:
        print(json.dumps({"event": "error", "reason": str(error)}), flush=True)
        sys.exit(1)
    except (KeyError, OSError, TypeError, ValueError):
        print('{"event":"error","reason":"gateway_start_failed"}', flush=True)
        sys.exit(1)
