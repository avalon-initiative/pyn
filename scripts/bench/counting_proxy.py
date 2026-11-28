#!/usr/bin/env python3
"""A TCP proxy that counts HTTP/1.1 requests and the bytes in each direction; writes JSON stats on SIGTERM.

usage: counting_proxy.py <listen-port> <target-port> <stats-file>
"""
import asyncio
import json
import signal
import sys

stats = {"requests": 0, "bytes_up": 0, "bytes_down": 0, "connections": 0}


class RequestCounter:
    """Follows the client side of an HTTP/1.1 stream: request heads, Content-Length and chunked bodies."""

    def __init__(self):
        self.buf = bytearray()
        self.state = "head"
        self.remaining = 0

    def feed(self, data: bytes):
        self.buf += data
        while True:
            if self.state == "head":
                end = self.buf.find(b"\r\n\r\n")
                if end < 0:
                    return
                head = bytes(self.buf[:end]).decode("latin-1").lower()
                del self.buf[: end + 4]
                stats["requests"] += 1
                if "transfer-encoding: chunked" in head:
                    self.state = "chunk-size"
                else:
                    length = 0
                    for line in head.split("\r\n"):
                        if line.startswith("content-length:"):
                            length = int(line.split(":", 1)[1])
                    self.remaining = length
                    self.state = "body"
            elif self.state == "body":
                take = min(self.remaining, len(self.buf))
                del self.buf[:take]
                self.remaining -= take
                if self.remaining:
                    return
                self.state = "head"
            elif self.state == "chunk-size":
                end = self.buf.find(b"\r\n")
                if end < 0:
                    return
                size = int(bytes(self.buf[:end]).split(b";")[0], 16)
                del self.buf[: end + 2]
                if size == 0:
                    self.state = "trailer"
                else:
                    self.remaining = size + 2
                    self.state = "chunk"
            elif self.state == "chunk":
                take = min(self.remaining, len(self.buf))
                del self.buf[:take]
                self.remaining -= take
                if self.remaining:
                    return
                self.state = "chunk-size"
            elif self.state == "trailer":
                end = self.buf.find(b"\r\n")
                if end < 0:
                    return
                del self.buf[: end + 2]
                if end == 0:
                    self.state = "head"


async def pipe(reader, writer, key, counter=None):
    try:
        while True:
            data = await reader.read(1 << 18)
            if not data:
                break
            stats[key] += len(data)
            if counter is not None:
                counter.feed(data)
            writer.write(data)
            await writer.drain()
    except (ConnectionError, asyncio.CancelledError):
        pass
    finally:
        try:
            writer.close()
        except Exception:
            pass


async def main():
    listen, target, out = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]

    async def handle(cr, cw):
        stats["connections"] += 1
        try:
            sr, sw = await asyncio.open_connection("127.0.0.1", target)
        except OSError:
            cw.close()
            return
        await asyncio.gather(
            pipe(cr, sw, "bytes_up", RequestCounter()), pipe(sr, cw, "bytes_down")
        )

    server = await asyncio.start_server(handle, "127.0.0.1", listen)
    done = asyncio.Event()
    loop = asyncio.get_running_loop()
    loop.add_signal_handler(signal.SIGTERM, done.set)
    loop.add_signal_handler(signal.SIGINT, done.set)
    async with server:
        await done.wait()
    with open(out, "w") as f:
        json.dump(stats, f)


asyncio.run(main())
