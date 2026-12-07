"""Loopback-only SMTP/TLS and GitHub HTTPS peers for the joined M3 test."""

import base64
import hashlib
import hmac
import html
import json
import re
import secrets
import socketserver
import ssl
import threading
from contextlib import contextmanager
from email import policy
from email.parser import BytesParser
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from typing import cast
from urllib.parse import parse_qs, urlencode, urlsplit

GITHUB_ISSUER = 'https://github.com/login/oauth'
AUTHORIZE = '/login/oauth/authorize'
OAUTH_EXCHANGE = '/login/oauth/access_token'
INBOXES = {'alpha@example.test', 'alpha-new@example.test', 'beta@example.test', 'only@example.test', 'invited@example.test'}
SMTP_FROM = 'fixture-sender@example.test'


def tls_context(directory, label, names):
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.minimum_version = ssl.TLSVersion.TLSv1_2
    context.load_cert_chain(directory / f'{label}.pem', directory / f'{label}.key')

    def sni(_socket, hostname, _context):
        if hostname not in names:
            return ssl.ALERT_DESCRIPTION_UNRECOGNIZED_NAME
        return None

    context.sni_callback = sni
    return context


class Relay(socketserver.StreamRequestHandler):
    """Per-connection SMTP envelope; only the received RFC822 message survives DATA."""

    @property
    def relay(self) -> 'TLSRelay':
        return cast('TLSRelay', self.server)

    def reply(self, line):
        self.wfile.write((line + '\r\n').encode('ascii'))

    def line(self):
        return self.rfile.readline(8193)

    def handle(self):
        self.connection.settimeout(12)
        authenticated = sender = False
        recipient = None
        self.reply('220 mail.onboarding.test fixture')
        while line := self.line():
            if len(line) > 8192 or not line.endswith(b'\r\n'):
                return
            verb, _, arg = line[:-2].decode('ascii').partition(' ')
            if verb.upper() == 'EHLO' and arg:
                self.reply('250-mail.onboarding.test')
                self.reply('250 AUTH PLAIN')
            elif verb.upper() == 'AUTH' and arg.startswith('PLAIN '):
                authenticated = hmac.compare_digest(arg[6:], self.relay.smtp_auth)
                self.reply('235 Authenticated' if authenticated else '535 Authentication failed')
            elif verb.upper() == 'MAIL' and authenticated:
                sender = arg == f'FROM:<{SMTP_FROM}>'
                recipient = None
                self.reply('250 OK' if sender else '550 Unknown sender')
            elif verb.upper() == 'RCPT' and sender:
                match = re.fullmatch(r'TO:<([^>]+)>', arg)
                recipient = match[1] if match and match[1] in INBOXES else None
                self.reply('250 OK' if recipient else '550 Unknown recipient')
            elif verb.upper() == 'DATA' and recipient and not arg:
                self.reply('354 Send mail, end with dot')
                data = bytearray()
                while chunk := self.line():
                    if chunk == b'.\r\n':
                        break
                    if len(chunk) > 8192 or len(data) + len(chunk) > 16384:
                        return
                    data.extend(chunk[1:] if chunk.startswith(b'..') else chunk)
                else:
                    return
                message = BytesParser(policy=policy.default).parsebytes(data)
                if (message['From'].addresses[0].addr_spec != SMTP_FROM
                        or message['To'].addresses[0].addr_spec != recipient
                        or message['Subject'] not in {'Verify your Rothcold Host email', 'Reset your Rothcold Host password'}
                        or message.get_content_type() != 'text/plain'):
                    self.reply('554 Unexpected MIME message')
                    return
                tmp = self.relay.mail / f'{recipient}.tmp'
                tmp.write_bytes(data)
                tmp.replace(tmp.with_suffix('.eml'))
                sender, recipient = False, None
                self.reply('250 Accepted')
            elif verb.upper() == 'QUIT':
                self.reply('221 Closing connection')
                return
            elif verb.upper() == 'RSET':
                sender, recipient = False, None
                self.reply('250 OK')
            else:
                self.reply('503 Bad sequence')


class TLSRelay(socketserver.ThreadingTCPServer):
    daemon_threads = True

    def __init__(self, directory: Path, username: str, password: str):
        self.smtp_auth = base64.b64encode(f'\0{username}\0{password}'.encode()).decode()
        self.mail = directory / 'mail'
        self.context = tls_context(directory, 'smtp', {'mail.onboarding.test'})
        super().__init__(('127.0.0.1', 0), Relay)

    def get_request(self):
        connection, address = super().get_request()
        connection.settimeout(5)
        try:
            return self.context.wrap_socket(connection, server_side=True), address
        except OSError:
            connection.close()
            raise


class GitHub(BaseHTTPRequestHandler):
    @property
    def github(self) -> 'GitHubHTTPS':
        return cast('GitHubHTTPS', self.server)

    def log_message(self, format, *args):
        pass  # Do not print OAuth states, codes, or tokens.

    def send(self, status, payload=b'', *, content_type='text/plain', location=None):
        self.send_response(status)
        self.send_header('Content-Type', content_type)
        self.send_header('Content-Length', str(len(payload)))
        self.send_header('Cache-Control', 'no-store')
        if location:
            self.send_header('Location', location)
        self.end_headers()
        self.wfile.write(payload)

    def json(self, value):
        self.send(200, json.dumps(value).encode(), content_type='application/json')

    def event(self, name):
        with self.github.events.open('a') as out:
            out.write(name + '\n')

    def form(self):
        size = int(self.headers.get('Content-Length', '0'))
        if self.headers.get_content_type() != 'application/x-www-form-urlencoded' or not 0 < size <= 4096:
            return {}
        return self.fields(self.rfile.read(size).decode('ascii'))

    @staticmethod
    def fields(query):
        fields = parse_qs(query, keep_blank_values=True, max_num_fields=12)
        return {key: value[0] for key, value in fields.items() if len(value) == 1}

    def do_GET(self):
        url = urlsplit(self.path)
        host = self.headers.get('Host')
        if (host, url.path) == ('github.com', AUTHORIZE):
            fields = self.fields(url.query)
            state = fields.get('state', '')
            challenge = fields.get('code_challenge', '')
            callback = fields.get('redirect_uri', '')
            if (callback not in self.github.callbacks
                    or fields != {'client_id': self.github.client_id, 'redirect_uri': callback, 'scope': '',
                                  'state': state, 'code_challenge': challenge, 'code_challenge_method': 'S256'}
                    or not all(re.fullmatch(r'[A-Za-z0-9_-]{43}', v) for v in (state, challenge))
                    or state in self.github.intents):
                self.send(400)
                return
            self.github.intents[state] = (challenge, callback)
            self.send(200, f'''<!doctype html><title>Synthetic GitHub</title><h1>Synthetic GitHub consent</h1>
<form action="{AUTHORIZE}" method="post"><input type="hidden" name="state" value="{html.escape(state)}">
<button name="decision" value="approve">Authorize fixture</button>
<button name="decision" value="deny">Deny fixture</button>
<button name="decision" value="wrong-state">Wrong state fixture</button>
<button name="decision" value="empty-state">Empty state fixture</button>
<button name="decision" value="empty-code">Empty code fixture</button>
<button name="decision" value="wrong-path">Wrong path fixture</button></form>'''.encode(), content_type='text/html')
        elif (host, self.path) == ('api.github.com', '/user'):
            authorization = self.headers.get('Authorization', '')
            if (authorization not in self.github.tokens
                    or self.headers.get('Accept') != 'application/vnd.github+json'
                    or self.headers.get('X-GitHub-Api-Version') != '2022-11-28'):
                self.send(401)
                return
            self.github.tokens.remove(authorization)
            login = 'fixture-renamed' if self.github.renamed.exists() else 'fixture-before-rename'
            self.event(login)
            self.json({'id': 384701522, 'login': login})  # No email before or after the rename.
        else:
            self.send(404)

    def do_POST(self):
        host = self.headers.get('Host')
        fields = self.form()
        if (host, self.path) == ('github.com', AUTHORIZE):
            state = fields.get('state', '')
            decision = fields.get('decision')
            intent = self.github.intents.pop(state, None)
            if not intent or decision not in {'approve', 'deny', 'wrong-state', 'empty-state', 'empty-code', 'wrong-path'}:
                self.send(400)
                return
            challenge, callback = intent
            reply = {'state': state, 'iss': GITHUB_ISSUER}
            if decision == 'deny':
                self.event('denied')
                reply['error'] = 'access_denied'
            else:
                code = '' if decision == 'empty-code' else secrets.token_urlsafe(32)
                if code:
                    self.github.codes[code] = (challenge, callback)
                reply['code'] = code
                if decision == 'wrong-state':
                    reply['state'] = secrets.token_urlsafe(32)
                elif decision == 'empty-state':
                    reply['state'] = ''
                elif decision == 'wrong-path':
                    callback = next(other for other in self.github.callbacks if other != callback)
            self.send(303, location=callback + '?' + urlencode(reply))
        elif (host, self.path) == ('github.com', OAUTH_EXCHANGE):
            if (fields.keys() != {'client_id', 'client_secret', 'code', 'redirect_uri', 'code_verifier'}
                    or fields.get('client_id') != self.github.client_id
                    or not hmac.compare_digest(fields.get('client_secret', ''), self.github.client_secret)
                    or self.headers.get('Accept') != 'application/json'):
                self.send(400)
                return
            expected = self.github.codes.pop(fields.get('code', ''), None)
            digest = hashlib.sha256(fields.get('code_verifier', '').encode('ascii')).digest()
            challenge = base64.urlsafe_b64encode(digest).decode().rstrip('=')
            if expected != (challenge, fields.get('redirect_uri')):
                self.send(400)
                return
            token = secrets.token_urlsafe(32)
            self.github.tokens.add('Bearer ' + token)
            self.event('token')
            self.json({'access_token': token, 'token_type': 'bearer', 'scope': ''})
        else:
            self.send(404)


class GitHubHTTPS(HTTPServer):
    # A single-threaded HTTPS responder serializes consent, code use and token use.
    def __init__(self, directory: Path, callbacks: tuple[str, str], client_id: str, client_secret: str):
        self.callbacks, self.client_id, self.client_secret = callbacks, client_id, client_secret
        self.intents: dict[str, tuple[str, str]] = {}
        self.codes: dict[str, tuple[str, str]] = {}
        self.tokens: set[str] = set()
        self.events, self.renamed = directory / 'github-events', directory / 'github-renamed'
        self.context = tls_context(directory, 'github', {'github.com', 'api.github.com'})
        super().__init__(('127.0.0.1', 443), GitHub)

    def get_request(self):
        connection, address = super().get_request()
        connection.settimeout(5)
        try:
            return self.context.wrap_socket(connection, server_side=True), address
        except OSError:
            connection.close()
            raise


@contextmanager
def providers(directory: Path, callbacks, client_id, client_secret, smtp_user, smtp_password):
    with GitHubHTTPS(directory, callbacks, client_id, client_secret) as github, TLSRelay(directory, smtp_user, smtp_password) as smtp:
        threads = [threading.Thread(target=service.serve_forever, daemon=True) for service in (github, smtp)]
        for thread in threads:
            thread.start()
        try:
            yield smtp.server_address[1]
        finally:
            for service in (smtp, github):
                service.shutdown()
            for thread in threads:
                thread.join()
