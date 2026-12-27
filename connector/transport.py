"""Fixed-origin, single-attempt JSON transport for Mimir and model requests."""

import contextlib
import http.client
import json
import re
import socket
import ssl
import threading
import time
from urllib.parse import urlsplit

LOOPBACK = "http://127.0.0.1:8766"
MAX_BODY = 256 * 1024


class Invalid(Exception):
    """A local check failed or a peer explicitly rejected a request."""


class Unauthorized(Invalid):
    """Mimir rejected this binding, connection or scope."""


class Conflict(Invalid):
    """Mimir rejected a stale operation, not the entire binding."""


class Uncertain(Exception):
    """No definitive receipt. Never replay a claim or a model request."""


def require(condition):
    if not condition:
        raise Invalid()


def text(value, limit=32000) -> str:
    if not isinstance(value, str) or not value.strip() or len(value) > limit or "\x00" in value:
        raise Invalid()
    try:
        value.encode()
    except UnicodeError:
        raise Invalid() from None
    return value


def token(value):
    require(re.fullmatch(r"[a-zA-Z0-9._~+/=-]+", text(value, 8192)))
    return value


def runtime_secret(value):
    # The v2 bridge accepts only unpadded URL-safe 32-byte credentials.
    require(re.fullmatch(r"[A-Za-z0-9_-]{43}", text(value, 43)))
    return value


def encode(value):
    return json.dumps(value, ensure_ascii=False, allow_nan=False, separators=(",", ":")).encode()


def _unique(pairs):
    result = dict(pairs)
    require(len(result) == len(pairs))
    return result


def decode(data):
    try:
        result = json.loads(data.decode(), object_pairs_hook=_unique, parse_constant=lambda _: require(False))
        require(isinstance(result, dict))
        return result
    except (ValueError, RecursionError):
        raise Invalid() from None


def endpoint(url, *, model=False):
    require(re.fullmatch(r"https?://[A-Za-z0-9.-]+(?::[0-9]{1,5})?(?:/[A-Za-z0-9._/-]+)?", text(url, 2048)))
    parsed = urlsplit(url)
    require(parsed.port != 0 and ".." not in parsed.path and "//" not in parsed.path)
    if model:
        require(parsed.path.endswith("/chat/completions"))
        require(parsed.scheme == "https" or parsed.hostname == "127.0.0.1")
    else:
        require(not parsed.path and (parsed.scheme == "https" or url == LOOPBACK))
    return parsed


def system_tls():
    # create_default_context also honors SSLKEYLOGFILE and user-selected CAs.
    paths = ssl.get_default_verify_paths()
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    context.load_verify_locations(cafile=paths.openssl_cafile, capath=paths.openssl_capath)
    context.set_alpn_protocols(["http/1.1"])
    return context


def _watch(sock, done, cancel, deadline):
    while not done.wait(0.2):
        if time.monotonic() >= deadline or (cancel and cancel.is_set()):
            with contextlib.suppress(OSError):
                sock.shutdown(socket.SHUT_RDWR)
            break


def _headers(url, address, path, bearer, connection):
    # http.client would otherwise drop an explicit :443 and lowercase the host.
    headers = {"Host": address.netloc, "Content-Type": "application/json", "Accept": "application/json"}
    if url == LOOPBACK:
        headers["Origin"] = LOOPBACK
    if bearer is not None:
        headers["Authorization"] = "Bearer " + (runtime_secret(bearer) if path else token(bearer))
    if connection is not None:
        require(path is not None and bearer is not None)
        headers["X-Rothcold-Connection"] = runtime_secret(connection)
    return headers


def _check_response(status, *, runtime):
    if status == 200:
        return
    if runtime and status in (401, 403):
        raise Unauthorized()
    if runtime and status == 409:
        raise Conflict()
    if 400 <= status < 500 and status != 408 and not (runtime and status == 429):
        raise Invalid()
    raise Uncertain()


def post(url, body, *, path=None, bearer=None, connection=None, timeout=12, cancel=None):
    address = endpoint(url, model=path is None)
    headers = _headers(url, address, path, bearer, connection)
    payload = encode(body)
    require(len(payload) <= MAX_BODY)
    deadline = time.monotonic() + timeout
    # http.client does not consult proxies, follow redirects or retry a POST.
    args = (address.hostname, address.port)
    if address.scheme == "https":
        client = http.client.HTTPSConnection(*args, timeout=min(timeout, 10), context=system_tls())
    else:
        client = http.client.HTTPConnection(*args, timeout=min(timeout, 10))
    done = threading.Event()
    try:
        client.connect()
        if cancel and cancel.is_set():
            raise Uncertain()
        client.sock.settimeout(timeout)
        threading.Thread(target=_watch, args=(client.sock, done, cancel, deadline), daemon=True).start()
        client.request("POST", path or address.path, payload, headers)
        with client.getresponse() as response:
            _check_response(response.status, runtime=path is not None)
            raw = response.read(524289)
            if response.length or len(raw) > 524288 or time.monotonic() >= deadline:
                raise Uncertain()
            try:
                return decode(raw)
            except Invalid:
                raise Uncertain() from None
    except (OSError, http.client.HTTPException):
        raise Uncertain() from None
    finally:
        done.set()
        client.close()
