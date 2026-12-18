"""Fixture-only TLS ingress. Optionally attest the observed pairing connector peer."""

import asyncio
import ssl
import sys
from contextlib import suppress
from pathlib import Path


async def copy(source: asyncio.StreamReader, destination: asyncio.StreamWriter):
    while data := await source.read(65536):
        destination.write(data)
        await destination.drain()
    if destination.can_write_eof():
        destination.write_eof()


async def connector_request(reader, upstream, peer, audit=None):
    # One bounded HTTP/1.1 request per connection in the pairing fixture. Overwrite client input.
    head = (await reader.readuntil(b'\r\n\r\n'))[:-4].split(b'\r\n')
    headers = [head[0]]
    size = 0
    for line in head[1:]:
        name, _, value = line.partition(b':')
        if name.lower() in (b'x-rothcold-connector-ip', b'connection'):
            continue
        if name.lower() == b'transfer-encoding':
            raise ValueError('Expected known-length fixture request')
        if name.lower() == b'content-length':
            size = int(value)
        headers.append(line)
    if not 0 <= size <= 5 * 1024 * 1024:
        raise ValueError('Invalid fixture request size')
    headers.extend([b'X-Rothcold-Connector-IP: ' + peer.encode('ascii'), b'Connection: close', b'', b''])
    packet = b'\r\n'.join(headers) + await reader.readexactly(size)
    if audit is not None:
        audit(packet)
    upstream.write(packet)
    await upstream.drain()


async def run(address, port, backend_port, certificate, key, ready, connector_peer=False, audit=None):
    async def forward(client_reader, client_writer):
        upstream = None
        try:
            upstream_reader, upstream = await asyncio.open_connection('127.0.0.1', backend_port)
            if connector_peer:
                await connector_request(client_reader, upstream, client_writer.get_extra_info('peername')[0], audit)
                await copy(upstream_reader, client_writer)
                return
            pipes = {asyncio.create_task(copy(client_reader, upstream)),
                     asyncio.create_task(copy(upstream_reader, client_writer))}
            try:
                await asyncio.wait(pipes, return_when=asyncio.FIRST_COMPLETED)
            finally:
                for task in pipes:
                    task.cancel()
                await asyncio.gather(*pipes, return_exceptions=True)
        except (OSError, TimeoutError, asyncio.IncompleteReadError, asyncio.LimitOverrunError, ValueError):
            pass
        finally:
            for writer in (upstream, client_writer):
                if writer is not None:
                    writer.close()
                    with suppress(OSError, TimeoutError):
                        await writer.wait_closed()

    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.minimum_version = ssl.TLSVersion.TLSv1_2
    context.load_cert_chain(certificate, key)
    async with await asyncio.start_server(forward, address, port, ssl=context, ssl_handshake_timeout=5) as server:
        Path(ready).touch()
        await server.serve_forever()


if __name__ == '__main__':
    address, port, backend_port, cert, keyfile, marker = sys.argv[1:7]
    asyncio.run(run(address, int(port), int(backend_port), cert, keyfile, marker, sys.argv[7:] == ['--connector-peer']))
