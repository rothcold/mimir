"""Start the pinned image's Gateway after unprivileged profile setup."""

import os
import re
import ssl
import subprocess
import sys
from pathlib import Path


def add_private_ca(cert):
    try:
        ca = cert.read_bytes().strip()
        if not re.fullmatch(
            rb'-----BEGIN CERTIFICATE-----\s+[A-Za-z0-9+/=\r\n]+-----END CERTIFICATE-----', ca,
        ):
            raise ValueError('Expected one public certificate and no private key')
        ssl.create_default_context().load_verify_locations(cadata=ca.decode('ascii'))
    except (OSError, ValueError) as exc:
        raise SystemExit('Mount a readable PEM file with only the public CA certificate') from exc

    # aiohttp uses Python's default TLS context. Retain the image's public roots.
    roots = Path('/etc/ssl/certs/ca-certificates.crt').read_bytes()
    bundle = Path(os.environ['XDG_RUNTIME_DIR']) / 'rothcold-ca-bundle.pem'
    bundle.write_bytes(roots + b'\n' + ca + b'\n')
    os.environ['SSL_CERT_FILE'] = str(bundle)


def main():
    if os.getuid() == 0 or Path(os.environ.get('HERMES_HOME', '/')) != Path('/opt/data'):
        raise SystemExit('Refusing to run without the unprivileged Compose profile')
    inputs = Path('/opt/rothcold')
    cert = inputs / 'ca.crt'
    if cert.exists():
        add_private_ca(cert)
    subprocess.run([sys.executable, inputs / 'native_plugin.py', '--check'], check=True)
    os.execv(
        '/opt/hermes/bin/hermes', ['hermes', 'gateway', 'run', '--no-supervise'],
    )


if __name__ == '__main__':
    main()
