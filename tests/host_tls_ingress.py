"""Fixture-only TLS termination. Forward bytes unchanged to the real Host listener."""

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


async def run(address, port, backend_port, certificate, key, ready):
    async def forward(client_reader, client_writer):
        upstream = None
        try:
            upstream_reader, upstream = await asyncio.open_connection('127.0.0.1', backend_port)
            pipes = {asyncio.create_task(copy(client_reader, upstream)),
                     asyncio.create_task(copy(upstream_reader, client_writer))}
            try:
                await asyncio.wait(pipes, return_when=asyncio.FIRST_COMPLETED)
            finally:
                for task in pipes:
                    task.cancel()
                await asyncio.gather(*pipes, return_exceptions=True)
        except (OSError, TimeoutError):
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
    address, port, backend_port, cert, keyfile, marker = sys.argv[1:]
    asyncio.run(run(address, int(port), int(backend_port), cert, keyfile, marker))
