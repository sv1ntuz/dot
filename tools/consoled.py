#!/usr/bin/env python3
"""USB console daemon for Dot.

Waits for the phone's CDC-ACM port (1209:0001), opens it raw and
- appends everything it receives to logs/console.log (all boots) and
  logs/boot-YYYYmmdd-HHMMSS.log (one file per connection), with logs/latest.log
  pointing at the newest;
- forwards lines written to the FIFO logs/cmd.fifo to the phone (tools/cmd.py).

Run it once in the background: tools/consoled.py &   (tools/run.sh starts it).
Interactive alternative: picocom /dev/ttyACM0 (stop consoled first).
"""
import errno
import glob
import os
import select
import sys
import termios
import time
import tty

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
LOGS = os.path.join(ROOT, "logs")
VID, PID = "1209", "0001"


def find_port():
    for dev in sorted(glob.glob("/sys/class/tty/ttyACM*")):
        d = os.path.realpath(os.path.join(dev, "device"))
        for _ in range(4):  # interface -> device
            try:
                v = open(os.path.join(d, "idVendor")).read().strip()
                p = open(os.path.join(d, "idProduct")).read().strip()
                if (v, p) == (VID, PID):
                    return "/dev/" + os.path.basename(dev)
                break
            except FileNotFoundError:
                d = os.path.dirname(d)
    return None


def open_port(path):
    fd = os.open(path, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
    tty.setraw(fd)
    attrs = termios.tcgetattr(fd)
    attrs[2] |= termios.CLOCAL | termios.CREAD
    attrs[3] &= ~(termios.ECHO | termios.ECHONL | termios.ICANON)
    termios.tcsetattr(fd, termios.TCSANOW, attrs)
    return fd


def write_all(fd, data):
    """The port is non-blocking: keep writing until the phone took everything
    (it NAKs while its queue is full; binary uploads must not lose a byte)."""
    while data:
        select.select([], [fd], [], 5.0)
        try:
            n = os.write(fd, data)
        except BlockingIOError:
            continue
        data = data[n:]


def main():
    os.makedirs(LOGS, exist_ok=True)
    fifo = os.path.join(LOGS, "cmd.fifo")
    if not os.path.exists(fifo):
        os.mkfifo(fifo)
    # O_RDWR keeps the FIFO open even with no writer
    cfd = os.open(fifo, os.O_RDWR | os.O_NONBLOCK)
    pidfile = os.path.join(LOGS, "consoled.pid")
    open(pidfile, "w").write(str(os.getpid()))
    allf = open(os.path.join(LOGS, "console.log"), "ab", buffering=0)
    quiet = "-q" in sys.argv
    print("consoled: waiting for 1209:0001 ...", flush=True)
    while True:
        port = find_port()
        if not port:
            time.sleep(0.2)
            continue
        try:
            fd = open_port(port)
        except OSError as e:
            if e.errno == errno.EACCES:
                print(f"consoled: no access to {port}: install tools/70-dot.rules", flush=True)
                time.sleep(5)
            else:
                time.sleep(0.5)
            continue
        name = time.strftime("boot-%Y%m%d-%H%M%S.log")
        bootf = open(os.path.join(LOGS, name), "ab", buffering=0)
        latest = os.path.join(LOGS, "latest.log")
        try:
            os.remove(latest)
        except FileNotFoundError:
            pass
        os.symlink(name, latest)
        stamp = f"\n===== {time.strftime('%F %T')} connected {port} -> {name} =====\n".encode()
        allf.write(stamp)
        print(stamp.decode().strip(), flush=True)
        # give the phone the PC's clock and zone (the UI has no other time source)
        try:
            tz = time.localtime().tm_gmtoff // 60
            os.write(fd, f"time {int(time.time())} {tz}\r".encode())
        except OSError:
            pass
        try:
            while True:
                r, _, _ = select.select([fd, cfd], [], [], 1.0)
                if fd in r:
                    data = os.read(fd, 4096)
                    if not data:
                        raise OSError("eof")
                    allf.write(data)
                    bootf.write(data)
                    if not quiet:
                        sys.stdout.buffer.write(data)
                        sys.stdout.flush()
                if cfd in r:
                    write_all(fd, os.read(cfd, 65536))
                if not os.path.exists(port):
                    raise OSError("gone")
        except OSError as e:
            msg = f"\n===== {time.strftime('%F %T')} disconnected ({e}) =====\n".encode()
            allf.write(msg)
            print(msg.decode().strip(), flush=True)
            try:
                os.close(fd)
            except OSError:
                pass
            bootf.close()
            time.sleep(0.3)


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        pass
