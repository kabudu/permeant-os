"""Disposable drill only. Force an ambiguous PostgreSQL commit on one request."""
import json
from pathlib import Path
import runpy
import socket
import sys
import threading
import time

import psycopg


def main(worker, config, request):
    app = runpy.run_path(worker)
    settings = json.loads(Path(config).read_text())
    opts = app["postgres_options"](settings["adapters"]["postgres_report"])
    connect = psycopg.connect

    def committed(session):
        return session.execute("SELECT 1 FROM permeant.reports WHERE service=%s AND request=%s",
                               (settings["agent"], request)).fetchone()

    class Disconnect(psycopg.Connection):
        def commit(self):
            with connect(**opts, autocommit=True) as observer:
                if not committed(self) or committed(observer):
                    return super().commit()
                with socket.fromfd(self.fileno(), socket.AF_INET, socket.SOCK_STREAM) as sock:
                    def cut():
                        deadline = time.monotonic() + 2
                        while time.monotonic() < deadline:
                            if committed(observer):
                                sock.shutdown(socket.SHUT_RDWR)
                                print(json.dumps(dict(event="cut_after_commit",
                                                      unix_ms=time.time_ns()//1000000)), flush=True)
                                return
                            time.sleep(.01)

                    thread = threading.Thread(target=cut)
                    thread.start()
                    try:
                        # Hold the final server response until the observer drops the socket.
                        self.execute("COMMIT; SELECT pg_sleep(3)", prepare=False)
                    finally:
                        thread.join()
                    raise AssertionError("connection was not dropped")

    with connect(**opts, autocommit=True) as observer:
        if not committed(observer):
            psycopg.connect = Disconnect.connect
    app["serve"](settings)


if __name__ == "__main__":
    main(*sys.argv[1:])
