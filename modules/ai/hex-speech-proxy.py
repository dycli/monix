"""Narrow Unix-socket HTTP/1.1 proxy to Hex's local STT API.

Exposes only Hex's stateless transcription and streaming-transcription routes
over a group-restricted Unix socket, dynamically reading Hex's ephemeral port
and bearer token from local-api.json on each request.
"""

import asyncio
import json
import os
import re
import signal
import socket

SOCKET_PATH = os.environ.get("HEX_SPEECH_SOCKET", "/run/hex-speech/api.sock")
LOCAL_API_JSON = os.environ.get("HEX_LOCAL_API_JSON", "")

MAX_HEADER_BYTES = 65536
MAX_HEADERS = 64
MAX_CONTENT_LENGTH = 256 * 1024 * 1024
HEADER_TIMEOUT_SECS = 30.0
CONNECT_TIMEOUT_SECS = 3.0
CHUNK_SIZE = 16384

ALLOWED_ROUTES = (
    ("GET", re.compile(r"/health")),
    ("GET", re.compile(r"/capabilities")),
    ("POST", re.compile(r"/transcriptions")),
    ("POST", re.compile(r"/streams")),
    ("POST", re.compile(r"/streams/[0-9]+/audio")),
    ("GET", re.compile(r"/streams/[0-9]+/events")),
    ("POST", re.compile(r"/streams/[0-9]+/finish")),
    ("POST", re.compile(r"/streams/[0-9]+/cancel")),
    ("POST", re.compile(r"/streams/[0-9]+/heartbeat")),
)

FORWARDED_REQUEST_HEADERS = {
    "content-type": "Content-Type",
    "content-length": "Content-Length",
    "accept": "Accept",
    "x-hex-stream-token": "X-Hex-Stream-Token",
}

STRIPPED_RESPONSE_HEADERS = frozenset({"connection", "keep-alive"})


def is_allowed_route(method: str, raw_path: str) -> bool:
    return any(
        allowed_method == method and pattern.fullmatch(raw_path) is not None
        for allowed_method, pattern in ALLOWED_ROUTES
    )


def has_control_or_space(text: str) -> bool:
    return any(ord(ch) <= 0x20 or ord(ch) == 0x7F for ch in text)


def load_hex_api(path: str) -> tuple[int, str] | None:
    if not path:
        return None
    try:
        with open(path, "r", encoding="utf-8") as handle:
            data = json.load(handle)
    except (OSError, ValueError):
        return None
    if not isinstance(data, dict):
        return None
    port = data.get("port")
    token = data.get("token")
    if not isinstance(port, int) or isinstance(port, bool):
        return None
    if not (1 <= port <= 65535):
        return None
    if not isinstance(token, str) or not token:
        return None
    if "\r" in token or "\n" in token:
        return None
    return port, token


async def send_json_error(
    writer: asyncio.StreamWriter,
    status: int,
    reason: str,
    code: str,
) -> None:
    body = json.dumps({"code": code}, separators=(",", ":")).encode("utf-8")
    head = (
        f"HTTP/1.1 {status} {reason}\r\n"
        "Content-Type: application/json\r\n"
        f"Content-Length: {len(body)}\r\n"
        "Connection: close\r\n"
        "\r\n"
    ).encode("ascii")
    try:
        writer.write(head + body)
        await writer.drain()
    except (BrokenPipeError, ConnectionError):
        pass


async def close_writer(writer: asyncio.StreamWriter | None) -> None:
    if writer is None:
        return
    try:
        writer.close()
        await writer.wait_closed()
    except OSError:
        pass


async def read_http_head(
    reader: asyncio.StreamReader,
    timeout: float | None,
) -> tuple[bytes, list[bytes]] | None:
    async def next_line() -> bytes:
        if timeout is None:
            return await reader.readline()
        return await asyncio.wait_for(reader.readline(), timeout=timeout)

    start_line = await next_line()
    if not start_line:
        return None
    total = len(start_line)
    if total > MAX_HEADER_BYTES:
        raise ValueError("headers_too_large")

    headers: list[bytes] = []
    while True:
        line = await next_line()
        if not line:
            raise ValueError("incomplete_headers")
        total += len(line)
        if total > MAX_HEADER_BYTES:
            raise ValueError("headers_too_large")
        if line in (b"\r\n", b"\n"):
            break
        if len(headers) >= MAX_HEADERS:
            raise ValueError("headers_too_large")
        headers.append(line.rstrip(b"\r\n"))

    return start_line.rstrip(b"\r\n"), headers


def parse_request_headers(
    method: str,
    raw_headers: list[bytes],
) -> tuple[list[tuple[str, str]], int, bool, tuple[int, str, str] | None]:
    forwarded: list[tuple[str, str]] = []
    content_length: int | None = None
    expect_continue = False

    for raw_line in raw_headers:
        try:
            line = raw_line.decode("latin-1")
        except UnicodeDecodeError:
            return [], 0, False, (400, "Bad Request", "bad_request")
        if ":" not in line:
            return [], 0, False, (400, "Bad Request", "bad_request")
        raw_name, raw_value = line.split(":", 1)
        name = raw_name.strip()
        value = raw_value.strip()
        if not name or has_control_or_space(name):
            return [], 0, False, (400, "Bad Request", "bad_request")
        if "\r" in value or "\n" in value:
            return [], 0, False, (400, "Bad Request", "bad_request")

        lower = name.lower()
        if lower == "transfer-encoding":
            return [], 0, False, (411, "Length Required", "length_required")
        if lower == "expect" and value.lower() == "100-continue":
            expect_continue = True
            continue
        if lower == "content-length":
            if content_length is not None:
                return [], 0, False, (400, "Bad Request", "bad_request")
            if not value.isascii() or not value.isdigit():
                return [], 0, False, (400, "Bad Request", "bad_request")
            parsed = int(value)
            if parsed > MAX_CONTENT_LENGTH:
                return (
                    [],
                    0,
                    False,
                    (413, "Payload Too Large", "payload_too_large"),
                )
            content_length = parsed
            forwarded.append(("Content-Length", str(parsed)))
            continue
        canonical = FORWARDED_REQUEST_HEADERS.get(lower)
        if canonical is not None:
            forwarded.append((canonical, value))

    if content_length is None:
        content_length = 0
        if method == "POST":
            forwarded.append(("Content-Length", "0"))

    return forwarded, content_length, expect_continue, None


async def handle_client(
    reader: asyncio.StreamReader,
    writer: asyncio.StreamWriter,
) -> None:
    up_writer: asyncio.StreamWriter | None = None
    try:
        try:
            head = await read_http_head(reader, HEADER_TIMEOUT_SECS)
        except (asyncio.TimeoutError, asyncio.LimitOverrunError, ValueError):
            await send_json_error(writer, 400, "Bad Request", "bad_request")
            return
        if head is None:
            return

        request_line, raw_headers = head
        try:
            parts = request_line.decode("ascii").split(" ")
        except UnicodeDecodeError:
            await send_json_error(writer, 400, "Bad Request", "bad_request")
            return
        if len(parts) != 3:
            await send_json_error(writer, 400, "Bad Request", "bad_request")
            return
        method, target, version = parts
        if version not in ("HTTP/1.1", "HTTP/1.0"):
            await send_json_error(writer, 400, "Bad Request", "bad_request")
            return
        if not target.startswith("/") or "#" in target or has_control_or_space(target):
            await send_json_error(writer, 404, "Not Found", "not_found")
            return

        raw_path, sep, query = target.partition("?")
        if not is_allowed_route(method, raw_path):
            await send_json_error(writer, 404, "Not Found", "not_found")
            return

        forwarded, content_length, expect_continue, err = parse_request_headers(
            method, raw_headers
        )
        if err is not None:
            await send_json_error(writer, err[0], err[1], err[2])
            return

        api = load_hex_api(LOCAL_API_JSON)
        if api is None:
            await send_json_error(
                writer, 503, "Service Unavailable", "hex-unavailable"
            )
            return
        port, token = api

        try:
            up_reader, up_writer = await asyncio.wait_for(
                asyncio.open_connection("127.0.0.1", port),
                timeout=CONNECT_TIMEOUT_SECS,
            )
        except (OSError, asyncio.TimeoutError):
            await send_json_error(
                writer, 503, "Service Unavailable", "hex-unavailable"
            )
            return

        up_sock = up_writer.get_extra_info("socket")
        if up_sock is not None:
            try:
                up_sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
            except OSError:
                pass

        upstream_target = f"{raw_path}?{query}" if sep else raw_path
        req_lines = [
            f"{method} {upstream_target} HTTP/1.1",
            f"Host: 127.0.0.1:{port}",
            f"Authorization: Bearer {token}",
            "Connection: close",
        ]
        for hdr_name, hdr_value in forwarded:
            req_lines.append(f"{hdr_name}: {hdr_value}")
        req_head = ("\r\n".join(req_lines) + "\r\n\r\n").encode("latin-1")

        try:
            up_writer.write(req_head)
            await up_writer.drain()
        except (BrokenPipeError, ConnectionError):
            await send_json_error(
                writer, 503, "Service Unavailable", "hex-unavailable"
            )
            return

        if expect_continue and content_length > 0:
            writer.write(b"HTTP/1.1 100 Continue\r\n\r\n")
            await writer.drain()

        remaining = content_length
        while remaining > 0:
            chunk = await reader.read(min(remaining, 65536))
            if not chunk:
                return
            try:
                up_writer.write(chunk)
                await up_writer.drain()
            except (BrokenPipeError, ConnectionError):
                break
            remaining -= len(chunk)

        try:
            resp_head = await read_http_head(up_reader, None)
        except (OSError, asyncio.LimitOverrunError, ValueError):
            await send_json_error(
                writer, 503, "Service Unavailable", "hex-unavailable"
            )
            return
        if resp_head is None:
            await send_json_error(
                writer, 503, "Service Unavailable", "hex-unavailable"
            )
            return

        status_line, resp_headers = resp_head
        out_lines = [status_line]
        for raw_line in resp_headers:
            if b":" not in raw_line:
                continue
            hdr_name = raw_line.split(b":", 1)[0].strip().lower()
            if hdr_name.decode("latin-1") in STRIPPED_RESPONSE_HEADERS:
                continue
            out_lines.append(raw_line)
        out_lines.append(b"Connection: close")

        writer.write(b"\r\n".join(out_lines) + b"\r\n\r\n")
        await writer.drain()

        while True:
            chunk = await up_reader.read(CHUNK_SIZE)
            if not chunk:
                break
            writer.write(chunk)
            await writer.drain()
    except (BrokenPipeError, ConnectionError):
        pass
    finally:
        await close_writer(up_writer)
        await close_writer(writer)


async def run_server() -> None:
    if os.path.exists(SOCKET_PATH):
        os.unlink(SOCKET_PATH)

    server = await asyncio.start_unix_server(
        handle_client,
        path=SOCKET_PATH,
        limit=MAX_HEADER_BYTES,
    )
    os.chmod(SOCKET_PATH, 0o660)

    stop = asyncio.Event()
    loop = asyncio.get_running_loop()
    for sig in (signal.SIGINT, signal.SIGTERM):
        loop.add_signal_handler(sig, stop.set)

    try:
        await stop.wait()
    finally:
        server.close()
        await server.wait_closed()
        try:
            os.unlink(SOCKET_PATH)
        except FileNotFoundError:
            pass


if __name__ == "__main__":
    asyncio.run(run_server())
