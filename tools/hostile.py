#!/usr/bin/env python3
"""Sends nonsense to a running `peer --listen PORT`, and checks that it goes on.

    tools/hostile.py HOST PORT [CONNECTIONS]

Each connection sends something else: random bytes, the start of a good conversation that is
cut off or changed, or lengths that promise much more than comes. The numbers are the same
each time. At the end, a good start has to get a good answer.
"""

import random
import socket
import sys

GOOD = b"\x13/multistream/1.0.0\n\x07/noise\n"
HELLO = b"\x00\x20" + bytes(range(1, 33))


def make(numbers):
    kind = numbers.randrange(6)
    if kind == 0:
        return numbers.randbytes(numbers.randrange(5000))
    text = bytearray(GOOD + HELLO)
    if kind == 1:
        return bytes(text[: numbers.randrange(len(text))])
    if kind == 2:
        for _ in range(numbers.randrange(1, 4)):
            text[numbers.randrange(len(text))] = numbers.randrange(256)
        return bytes(text)
    if kind == 3:
        # A handshake that goes on with random messages.
        size = numbers.randrange(300)
        return bytes(text) + size.to_bytes(2, "big") + numbers.randbytes(size)
    if kind == 4:
        return GOOD[:20] + b"\xff" * numbers.randrange(1, 12)
    return GOOD + b"\xff\xff" + numbers.randbytes(numbers.randrange(70000))


def main():
    host, port = sys.argv[1], int(sys.argv[2])
    count = int(sys.argv[3]) if len(sys.argv) > 3 else 2000
    numbers = random.Random(1)
    for i in range(count):
        with socket.create_connection((host, port), timeout=10) as link:
            try:
                link.sendall(make(numbers))
                if numbers.randrange(2):
                    link.settimeout(0.02)
                    link.recv(1000)
            except OSError:
                pass
    with socket.create_connection((host, port), timeout=10) as link:
        link.sendall(GOOD + HELLO)
        answer = b""
        while len(answer) < 28 + 200:
            part = link.recv(1000)
            if not part:
                break
            answer += part
    if not answer.startswith(GOOD) or len(answer) < 28 + 200:
        sys.exit("no good answer after %d connections" % count)
    print("%d hostile connections, and the next good one was answered" % count)


if __name__ == "__main__":
    main()
