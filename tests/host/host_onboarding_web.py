"""Stage and drive the real Hosted/Chromium fixture; never read an owner home."""

import json
import os
import re
import secrets
import socket
import subprocess
import sys
import time
from contextlib import ExitStack, contextmanager
from pathlib import Path

from host_onboarding_providers import SMTP_FROM, providers

WEB_HOST = 'web.onboarding.test'
NOISE_HOST = 'noise.onboarding.test'
MAIL_HOST = 'mail.onboarding.test'


def prepare(directory):
    def openssl(*args):
        subprocess.run(['openssl', *args], cwd=directory, check=True,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    openssl('req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '1', '-subj', '/CN=Disposable M3 Web CA',
            '-addext', 'basicConstraints=critical,CA:TRUE', '-addext', 'keyUsage=critical,keyCertSign,cRLSign',
            '-keyout', 'ca.key', '-out', 'ca.pem')
    for label, names in {'github': ['github.com', 'api.github.com'], 'smtp': [MAIL_HOST],
                         'ingress': [WEB_HOST, NOISE_HOST]}.items():
        openssl('req', '-newkey', 'rsa:2048', '-nodes', '-subj', f'/CN={names[0]}',
                '-keyout', f'{label}.key', '-out', 'leaf.csr')
        sans = ','.join(f'DNS:{name}' for name in names)
        (directory / 'leaf.ext').write_text(f'subjectAltName={sans}\nextendedKeyUsage=serverAuth\n'
                                           'basicConstraints=critical,CA:FALSE\n'
                                           'keyUsage=critical,digitalSignature,keyEncipherment\n')
        openssl('x509', '-req', '-in', 'leaf.csr', '-CA', 'ca.pem', '-CAkey', 'ca.key', '-CAcreateserial',
                '-days', '1', '-extfile', 'leaf.ext', '-out', f'{label}.pem')
    (directory / 'ca.key').unlink()
    openssl('x509', '-in', 'ca.pem', '-outform', 'der', '-out', 'source/fixture-ca.der')

    # Exactly two trust-store substitutions in the disposable build. The fixed GitHub URL,
    # HTTP client settings, SMTP TLS/auth path, and all real application handlers are untouched.
    target = directory / 'source' / 'server' / 'src' / 'host_onboarding' / 'providers.rs'
    source = target.read_text()
    ca = 'include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../fixture-ca.der")).as_slice()'
    changes = {
        'TlsParameters::builder(host.clone())\n            .build_rustls()': f'''TlsParameters::builder(host.clone())
            .certificate_store(lettre::transport::smtp::client::CertificateStore::None)
            .add_root_certificate(lettre::transport::smtp::client::Certificate::from_der({ca}.to_vec())
                .map_err(|_| setting(SMTP_HOST))?)
            .build_rustls()''',
        'github_client(webpki_roots::TLS_SERVER_ROOTS.iter().cloned())': f'''github_client({{
            let mut roots = rustls::RootCertStore::empty();
            roots.add(rustls::pki_types::CertificateDer::from({ca}))
                .map_err(|_| io::Error::other("Invalid fixture CA"))?;
            roots.roots
        }})''',
    }
    # Check both anchors before writing anything, including when checking an integration update.
    if any(source.count(anchor) != 1 for anchor in changes):
        raise SystemExit('Provider trust-store seam changed; check the fixture substitutions against current TLS setup.')
    for anchor, replacement in changes.items():
        source = source.replace(anchor, replacement)
    target.write_text(source)


def wait_for(test, label, seconds=20):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if test():
            return
        time.sleep(0.1)
    raise SystemExit(f'Timed out waiting for {label}')


@contextmanager
def process(directory, label, args, *, env=None):
    with (directory / f'{label}.log').open('wb') as log:
        child = subprocess.Popen(args, cwd=directory, env=env, stdin=subprocess.DEVNULL, stdout=log, stderr=log)
        try:
            yield child
        finally:
            if child.poll() is None:
                child.terminate()
                try:
                    child.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    child.kill()
                    child.wait()


def wait_port(child, port, label):
    def ready():
        if child.poll() is not None:
            raise SystemExit(f'{label} exited before binding (status {child.returncode})')
        try:
            with socket.create_connection(('127.0.0.1', port), timeout=0.3):
                return True
        except OSError:
            return False

    wait_for(ready, label)


def free_ports(count):
    with ExitStack() as stack:
        sockets = [stack.enter_context(socket.socket()) for _ in range(count)]
        for bound in sockets:
            bound.bind(('127.0.0.1', 0))
        return [bound.getsockname()[1] for bound in sockets]


def bind_fixture_hosts(directory):
    links = json.loads(subprocess.check_output(['ip', '-json', 'link', 'show']))
    if [link['ifname'] for link in links] != ['lo']:
        raise SystemExit('Expected a disposable loopback-only network namespace')
    subprocess.run(['ip', 'link', 'set', 'lo', 'up'], check=True)
    hosts = directory / 'hosts'
    names = ['localhost', WEB_HOST, NOISE_HOST, MAIL_HOST, 'github.com', 'api.github.com']
    hosts.write_text('127.0.0.1 ' + ' '.join(names) + '\n')
    nsswitch = directory / 'nsswitch.conf'
    nsswitch.write_text('hosts: files\npasswd: files\ngroup: files\n')
    subprocess.run(['mount', '--bind', hosts, '/etc/hosts'], check=True)
    subprocess.run(['mount', '--bind', nsswitch, '/etc/nsswitch.conf'], check=True)
    if any(socket.gethostbyname(name) != '127.0.0.1' for name in names):
        raise SystemExit('Fixture hostnames did not resolve to loopback')


def run(directory, node, shots):
    os.umask(0o077)
    bind_fixture_hosts(directory)
    test_dir = Path(__file__).resolve().parent
    test_host = directory / 'target' / 'debug' / 'rothcold-agent'
    normal_host = directory / 'host-normal'
    web_port, web_tls, noise_tls, ws_port, noise_port, integration_port = free_ports(6)
    origin = f'https://{WEB_HOST}:{web_tls}'
    authority = f'{NOISE_HOST}:{noise_tls}'
    host_env = {
        'PATH': os.environ['PATH'], 'HOME': os.environ['HOME'],
        'ROTHCOLD_AGENT_MODE': 'hosted',
        'ROTHCOLD_HOST_DATA_DIR': str(directory / 'host-data'),
        'ROTHCOLD_HOST_DATABASE_URL': f'host={directory}/pg port=5432 user=onboarding dbname=onboarding',
        'ROTHCOLD_HOST_INTEGRATION_BIND': f'127.0.0.1:{integration_port}',
        'ROTHCOLD_HOST_INTEGRATION_HOST': authority,
        'ROTHCOLD_NOISE_NATIVE_BIND': f'127.0.0.1:{noise_port}',
        'ROTHCOLD_NOISE_WS_BIND': f'127.0.0.1:{ws_port}',
        'ROTHCOLD_NOISE_WS_HOST': authority,
        'ROTHCOLD_NOISE_WS_ORIGIN': origin,
    }
    # Public pin comes from the normal Host key store, not the TLS fixture.
    pin = subprocess.check_output([normal_host, 'noise-pin'], text=True, env=host_env).strip()
    if not re.fullmatch('[0-9a-f]{64}', pin):
        raise SystemExit('Host did not report a Noise pin')
    web = directory / 'web'
    config = web / 'fixture.json'
    config.write_text(json.dumps({
        'defaultBackend': 'official',
        'backends': {'official': {'label': 'M3 acceptance fixture', 'upstream': f'https://{authority}/noise'}},
        'official': {'version': 1, 'backend': 'official', 'pin': pin},
    }))
    web_env = host_env | {'ROTHCOLD_WEB_CONFIG': str(config), 'ROTHCOLD_WEB_ORIGIN': origin,
                          'ROTHCOLD_WEB_PORT': str(web_port), 'NODE_EXTRA_CA_CERTS': str(directory / 'ca.pem')}
    trust = Path(os.environ['HOME']) / '.pki' / 'nssdb'
    trust.mkdir(parents=True)
    subprocess.run(['certutil', '-N', '-d', f'sql:{trust}', '--empty-password'], check=True)
    subprocess.run(['certutil', '-A', '-d', f'sql:{trust}', '-t', 'C,,', '-n', 'Disposable M3 Web CA',
                    '-i', directory / 'ca.pem'], check=True)

    def ingress(label, tls_port, inner_port, stack):
        ready = directory / f'{label}-ready'
        stack.enter_context(process(directory, label, [sys.executable, '-B', test_dir / 'host_tls_ingress.py',
                            '127.0.0.1', str(tls_port), str(inner_port), directory / 'ingress.pem',
                            directory / 'ingress.key', ready]))
        wait_for(ready.exists, label, 5)

    legacy_callback, callback = origin + '/', origin + '/auth/callback'
    client_id, client_secret, smtp_user, smtp_password = [secrets.token_urlsafe(24) for _ in range(4)]
    with ExitStack() as fixed:
        web_child = fixed.enter_context(process(directory, 'web', [node, web / 'server.mjs'], env=web_env))
        wait_port(web_child, web_port, 'built Web')
        ingress('web-ingress', web_tls, web_port, fixed)
        ingress('noise-ingress', noise_tls, ws_port, fixed)
        with providers(directory, (legacy_callback, callback), client_id, client_secret, smtp_user, smtp_password) as smtp_port:
            registration_env = host_env | {
                'ROTHCOLD_HOST_REGISTRATION': '1',
                'ROTHCOLD_HOST_ONBOARDING_KEY': secrets.token_urlsafe(32),
                'ROTHCOLD_HOST_SMTP_HOST': MAIL_HOST, 'ROTHCOLD_HOST_SMTP_PORT': str(smtp_port),
                'ROTHCOLD_HOST_SMTP_TLS': 'implicit', 'ROTHCOLD_HOST_SMTP_USERNAME': smtp_user,
                'ROTHCOLD_HOST_SMTP_PASSWORD': smtp_password, 'ROTHCOLD_HOST_SMTP_FROM': SMTP_FROM,
                'ROTHCOLD_HOST_GITHUB_CLIENT_ID': client_id, 'ROTHCOLD_HOST_GITHUB_CLIENT_SECRET': client_secret,
                'ROTHCOLD_HOST_GITHUB_CALLBACK': callback,
            }
            browser_env = dict(os.environ) | {'FIXTURE_ORIGIN': origin, 'FIXTURE_DIR': str(directory),
                                              'FIXTURE_SCREENSHOTS': shots, 'SHOTS': shots}

            def wait_for_restart(marker, seconds):
                wait_for(lambda: browser.poll() is not None or (directory / marker).is_file(),
                         f'Chromium checkpoint: {marker}', seconds)
                if browser.poll() is not None:
                    print((directory / 'chromium.log').read_text(), end='')
                    raise SystemExit(f'Chromium exited before reaching {marker}')

            legacy_env = registration_env | {'ROTHCOLD_HOST_GITHUB_CALLBACK': legacy_callback}
            with process(directory, 'host-legacy-callback', [test_host], env=legacy_env) as host:
                wait_port(host, ws_port, 'legacy-callback Host')
                browser = fixed.enter_context(process(directory, 'chromium', [node, test_dir.parent / 'browser' / 'browser-host-onboarding.cjs'],
                                                      env=browser_env))
                wait_for_restart('callback-path-cutover', 30)

            with process(directory, 'host-on', [test_host], env=registration_env) as host:
                wait_port(host, ws_port, 'registration-enabled Host')
                (directory / 'callback-path-ready').touch()
                wait_for_restart('email-only-restart', 150)

            email_env = {key: value for key, value in registration_env.items()
                         if not key.startswith('ROTHCOLD_HOST_GITHUB_')}
            email_env['ROTHCOLD_HOST_REGISTRATION'] = 'email'
            with process(directory, 'host-email', [test_host], env=email_env) as host:
                wait_port(host, ws_port, 'email-only Host')
                (directory / 'email-only-ready').touch()
                wait_for_restart('invite-restart', 110)

            invite_env = registration_env | {'ROTHCOLD_HOST_INVITES': '1'}
            with process(directory, 'host-invites', [test_host], env=invite_env) as host:
                wait_port(host, ws_port, 'invite-only Host')
                (directory / 'invite-ready').touch()
                wait_for_restart('disable-registration', 90)
        disabled = fixed.enter_context(process(directory, 'host-off', [normal_host], env=host_env | {
            'ROTHCOLD_HOST_REGISTRATION': '0',
        }))
        wait_port(disabled, ws_port, 'provider-disabled Host')
        (directory / 'registration-disabled').touch()
        result = browser.wait(timeout=45)
        print((directory / 'chromium.log').read_text(), end='')
        if result:
            raise SystemExit('Chromium failed the provider-disabled checkpoint')


if __name__ == '__main__':
    mode, path, *arguments = sys.argv[1:]
    if mode == 'prepare' and not arguments:
        prepare(Path(path))
    elif mode == 'run' and len(arguments) == 2:
        run(Path(path), *arguments)
    else:
        raise SystemExit('Expected prepare <scratch> or run <scratch> <node> <screenshots>')
