#!/usr/bin/env python3
"""Zero-knowledge static & encrypted-vault server for https://iq.su.is.

Security & privacy guarantees:
  - Runs as dedicated `iq:iq` system user; SQLite DB lives in 0700 /var/lib/iq/iq.db (0600).
  - Never receives or stores plaintext answers, scores, or personality responses.
  - Client authenticates with PBKDF2-derived auth_token, verified server-side via scrypt.
  - Client encrypts/decrypts all vault data locally with AES-256-GCM before upload.
  - Zero sensitive request/token logging.
"""
import hashlib
import hmac
import json
import os
import re
import secrets
import sqlite3
import sys
import threading
import time
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

BASE_DIR = Path(__file__).resolve().parent
LISTEN_HOST = os.environ.get("IQ_HOST", "127.0.0.1")
LISTEN_PORT = int(os.environ.get("IQ_PORT", "8996"))
DATA_DIR = Path(os.environ.get("IQ_DATA_DIR", "/var/lib/iq"))
DB_PATH = DATA_DIR / "iq.db"

MAX_BODY_BYTES = 2 * 1024 * 1024  # 2 MiB ceiling for ciphertext blobs
VAULT_ID_RE = re.compile(r"^[0-9a-f]{16,64}$")

STATIC_FILES = {
    "/": ("index.html", "text/html; charset=utf-8", "no-cache"),
    "/index.html": ("index.html", "text/html; charset=utf-8", "no-cache"),
    "/style.css": ("style.css", "text/css; charset=utf-8", "no-cache"),
    "/app.js": ("app.js", "application/javascript; charset=utf-8", "no-cache"),
    "/psychometrics.js": ("psychometrics.js", "application/javascript; charset=utf-8", "no-cache"),
    "/crypto.js": ("crypto.js", "application/javascript; charset=utf-8", "no-cache"),
    "/banks/vocab.json": ("vocab_bank.json", "application/json; charset=utf-8", "public, max-age=3600"),
    "/banks/viqt.json": ("viqt_bank.json", "application/json; charset=utf-8", "public, max-age=3600"),
    "/banks/marsib.json": ("marsib_bank.json", "application/json; charset=utf-8", "public, max-age=3600"),
    "/banks/bfas.json": ("bfas_bank.json", "application/json; charset=utf-8", "public, max-age=3600"),
    "/banks/rationality.json": ("rationality_bank.json", "application/json; charset=utf-8", "public, max-age=3600"),
}

MARSIB_FILE_RE = re.compile(r"^/assets/marsib/(m\d{2}_(?:q|t[1-4])\.jpeg)$")

DB_LOCK = threading.Lock()


def init_db():
    DATA_DIR.mkdir(parents=True, exist_ok=True)
    try:
        os.chmod(DATA_DIR, 0o700)
    except OSError:
        pass
    conn = sqlite3.connect(str(DB_PATH), check_same_thread=False)
    conn.execute("PRAGMA journal_mode=WAL;")
    conn.execute("PRAGMA synchronous=NORMAL;")
    conn.execute(
        """
        CREATE TABLE IF NOT EXISTS vaults (
            vault_id   TEXT PRIMARY KEY,
            auth_salt  BLOB NOT NULL,
            auth_hash  BLOB NOT NULL,
            ciphertext TEXT NOT NULL,
            version    INTEGER NOT NULL DEFAULT 1,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );
        """
    )
    conn.commit()
    try:
        os.chmod(DB_PATH, 0o600)
    except OSError:
        pass
    return conn


CONN = None


def hash_auth_token(auth_token: str, salt: bytes) -> bytes:
    return hashlib.scrypt(
        auth_token.encode("utf-8"),
        salt=salt,
        n=16384,
        r=8,
        p=1,
        dklen=32,
    )


def verify_auth_token(auth_token: str, salt: bytes, expected_hash: bytes) -> bool:
    if not isinstance(auth_token, str) or len(auth_token) < 16 or len(auth_token) > 256:
        return False
    computed = hash_auth_token(auth_token, salt)
    return hmac.compare_digest(computed, expected_hash)


class IQHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        # Intentionally suppress detailed per-request access logs for privacy
        pass

    def _send_security_headers(self):
        self.send_header("X-Content-Type-Options", "nosniff")
        self.send_header("X-Frame-Options", "DENY")
        self.send_header("Referrer-Policy", "no-referrer")
        self.send_header(
            "Content-Security-Policy",
            "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; "
            "img-src 'self' data:; font-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'",
        )

    def _send_json(self, status: int, obj: dict):
        body = json.dumps(obj, separators=(",", ":")).encode("utf-8")
        self.send_response(status)
        self._send_security_headers()
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _read_json(self):
        try:
            length = int(self.headers.get("Content-Length", "0"))
        except ValueError:
            self._send_json(HTTPStatus.BAD_REQUEST, {"error": "Invalid Content-Length"})
            return None
        if length <= 0 or length > MAX_BODY_BYTES:
            self._send_json(HTTPStatus.REQUEST_ENTITY_TOO_LARGE if length > MAX_BODY_BYTES else HTTPStatus.BAD_REQUEST, {"error": "Invalid payload size"})
            return None
        raw = self.rfile.read(length)
        try:
            data = json.loads(raw.decode("utf-8"))
            if not isinstance(data, dict):
                raise ValueError("Expected JSON object")
            return data
        except Exception:
            self._send_json(HTTPStatus.BAD_REQUEST, {"error": "Malformed JSON"})
            return None

    def do_GET(self):
        path = self.path.split("?", 1)[0]
        if path == "/healthz":
            return self._send_json(HTTPStatus.OK, {"ok": True})

        m_img = MARSIB_FILE_RE.match(path)
        if m_img:
            fp = BASE_DIR / "marsib" / m_img.group(1)
            if not fp.is_file():
                return self._send_json(HTTPStatus.NOT_FOUND, {"error": "Image missing"})
            body = fp.read_bytes()
            self.send_response(HTTPStatus.OK)
            self._send_security_headers()
            self.send_header("Content-Type", "image/jpeg")
            self.send_header("Cache-Control", "public, max-age=86400")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return

        entry = STATIC_FILES.get(path)
        if not entry:
            return self._send_json(HTTPStatus.NOT_FOUND, {"error": "Not found"})
        filename, content_type, cache_ctl = entry
        fp = BASE_DIR / filename
        if not fp.is_file():
            return self._send_json(HTTPStatus.NOT_FOUND, {"error": "Asset missing"})
        body = fp.read_bytes()
        self.send_response(HTTPStatus.OK)
        self._send_security_headers()
        self.send_header("Content-Type", content_type)
        self.send_header("Cache-Control", cache_ctl)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        path = self.path.split("?", 1)[0]
        data = self._read_json()
        if data is None:
            return

        vault_id = data.get("vault_id", "")
        if not isinstance(vault_id, str) or not VAULT_ID_RE.match(vault_id):
            return self._send_json(HTTPStatus.BAD_REQUEST, {"error": "Invalid vault_id"})

        if path == "/api/vault/check":
            with DB_LOCK:
                row = CONN.execute("SELECT 1 FROM vaults WHERE vault_id = ?", (vault_id,)).fetchone()
            return self._send_json(HTTPStatus.OK, {"exists": bool(row)})

        auth_token = data.get("auth_token", "")

        if path == "/api/vault/create":
            ciphertext = data.get("ciphertext", "")
            if not isinstance(auth_token, str) or len(auth_token) < 16 or not isinstance(ciphertext, str) or len(ciphertext) < 10:
                return self._send_json(HTTPStatus.BAD_REQUEST, {"error": "Invalid vault payload"})
            salt = secrets.token_bytes(16)
            auth_hash = hash_auth_token(auth_token, salt)
            now = int(time.time())
            with DB_LOCK:
                exists = CONN.execute("SELECT 1 FROM vaults WHERE vault_id = ?", (vault_id,)).fetchone()
                if exists:
                    return self._send_json(HTTPStatus.CONFLICT, {"error": "Vault already exists"})
                CONN.execute(
                    "INSERT INTO vaults (vault_id, auth_salt, auth_hash, ciphertext, version, created_at, updated_at) "
                    "VALUES (?, ?, ?, ?, 1, ?, ?)",
                    (vault_id, salt, auth_hash, ciphertext, now, now),
                )
                CONN.commit()
            return self._send_json(HTTPStatus.CREATED, {"version": 1, "updated_at": now})

        if path == "/api/vault/get":
            with DB_LOCK:
                row = CONN.execute(
                    "SELECT auth_salt, auth_hash, ciphertext, version, updated_at FROM vaults WHERE vault_id = ?",
                    (vault_id,),
                ).fetchone()
            if not row:
                return self._send_json(HTTPStatus.NOT_FOUND, {"error": "Vault not found"})
            salt, expected_hash, ciphertext, version, updated_at = row
            if not verify_auth_token(auth_token, salt, expected_hash):
                return self._send_json(HTTPStatus.UNAUTHORIZED, {"error": "Unauthorized"})
            return self._send_json(
                HTTPStatus.OK,
                {"ciphertext": ciphertext, "version": version, "updated_at": updated_at},
            )

        return self._send_json(HTTPStatus.NOT_FOUND, {"error": "Not found"})

    def do_PUT(self):
        path = self.path.split("?", 1)[0]
        if path != "/api/vault":
            return self._send_json(HTTPStatus.NOT_FOUND, {"error": "Not found"})
        data = self._read_json()
        if data is None:
            return
        vault_id = data.get("vault_id", "")
        auth_token = data.get("auth_token", "")
        ciphertext = data.get("ciphertext", "")
        expected_version = data.get("expected_version")
        if not isinstance(vault_id, str) or not VAULT_ID_RE.match(vault_id) or not isinstance(ciphertext, str) or len(ciphertext) < 10:
            return self._send_json(HTTPStatus.BAD_REQUEST, {"error": "Invalid request"})

        now = int(time.time())
        with DB_LOCK:
            row = CONN.execute(
                "SELECT auth_salt, auth_hash, version FROM vaults WHERE vault_id = ?",
                (vault_id,),
            ).fetchone()
            if not row:
                return self._send_json(HTTPStatus.NOT_FOUND, {"error": "Vault not found"})
            salt, expected_hash, cur_version = row
            if not verify_auth_token(auth_token, salt, expected_hash):
                return self._send_json(HTTPStatus.UNAUTHORIZED, {"error": "Unauthorized"})
            if expected_version is not None and expected_version != cur_version:
                return self._send_json(HTTPStatus.CONFLICT, {"error": "Version conflict", "version": cur_version})
            new_version = cur_version + 1
            CONN.execute(
                "UPDATE vaults SET ciphertext = ?, version = ?, updated_at = ? WHERE vault_id = ?",
                (ciphertext, new_version, now, vault_id),
            )
            CONN.commit()
        return self._send_json(HTTPStatus.OK, {"version": new_version, "updated_at": now})

    def do_DELETE(self):
        path = self.path.split("?", 1)[0]
        if path != "/api/vault":
            return self._send_json(HTTPStatus.NOT_FOUND, {"error": "Not found"})
        data = self._read_json()
        if data is None:
            return
        vault_id = data.get("vault_id", "")
        auth_token = data.get("auth_token", "")
        if not isinstance(vault_id, str) or not VAULT_ID_RE.match(vault_id):
            return self._send_json(HTTPStatus.BAD_REQUEST, {"error": "Invalid request"})

        with DB_LOCK:
            row = CONN.execute(
                "SELECT auth_salt, auth_hash FROM vaults WHERE vault_id = ?",
                (vault_id,),
            ).fetchone()
            if not row:
                return self._send_json(HTTPStatus.NOT_FOUND, {"error": "Vault not found"})
            salt, expected_hash = row
            if not verify_auth_token(auth_token, salt, expected_hash):
                return self._send_json(HTTPStatus.UNAUTHORIZED, {"error": "Unauthorized"})
            CONN.execute("DELETE FROM vaults WHERE vault_id = ?", (vault_id,))
            CONN.commit()
        return self._send_json(HTTPStatus.OK, {"deleted": True})


def main():
    global CONN
    CONN = init_db()
    server = ThreadingHTTPServer((LISTEN_HOST, LISTEN_PORT), IQHandler)
    print(f"iq.su.is listening on http://{LISTEN_HOST}:{LISTEN_PORT} (db={DB_PATH})", file=sys.stderr, flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()


if __name__ == "__main__":
    main()
