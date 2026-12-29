"""Run the Decisions commands through a disposable broker on Unix."""

from contextlib import chdir
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import select
import shutil
import socket
import ssl
import struct
import subprocess
import tempfile
import threading
import time

HERE = Path(__file__).resolve().parent
KEY = "offline-placeholder"
MODEL = "typesafe/jev-1.13"
FACT = dict(tool="bash", outcome="failure", ageMs=17, bytes=512, pinned=False)
QUESTION = "What does this need?"
TEXT = "Is the build green?"
CHOOSE = ["choose", json.dumps({
    "backend": "openrouter-jev", "model": MODEL, "evidence": [FACT],
    "labels": ["retry", "stop"], "requireProbabilities": False,
})]
LIST = ["ask", "--question", QUESTION]
ROWS = [f"Build {n} passed" for n in range(40)]
ASK = LIST + ["--answer", "reply", "--answer", "ignore", "--text", TEXT]


class Loopback(HTTPServer):
    def get_request(self):
        connection, address = super().get_request()
        connection.settimeout(5)
        return self.tls.wrap_socket(connection, server_side=True), address


class Decisions(BaseHTTPRequestHandler):
    def do_POST(self):
        length = int(self.headers["Content-Length"])
        if not 0 < length <= 65536:
            self.send_error(413)
            return
        body = json.loads(self.rfile.read(length))
        authorized = self.headers.get_all("Authorization") == ["Bearer " + KEY]
        self.server.calls.append((self.headers["Host"], self.path, authorized, body))
        answers = {}
        for key, question in body["questions"].items():
            match question["type"]:
                case "noul":
                    answers[key] = {"type": "noul", "noul": 0.75}
                case "choice":
                    choice = "retry" if "retry" in question["criteria"] else "reply"
                    answers[key] = {"type": "choice", "choice": choice}
                case other:
                    raise ValueError(f"unexpected question type {other}")
        reply = json.dumps({"model": body["model"], "answers": answers}).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(reply)))
        self.end_headers()
        self.wfile.write(reply)

    def log_message(self, *args):
        pass


def run(caller, argv, rows):
    # Broker v1alpha2 Run takes a length-prefixed frame and descriptors for optional stdin, then stdout.
    invocation = os.urandom(8).hex()
    request = {
        "operation": "run", "word": "decide", "argv": [{"text": a} for a in argv],
        "invocation": invocation, "streams": {"stdin": bool(rows)}, "sendsRemaining": 0,
        "traceParent": f"00-{os.urandom(16).hex()}-{invocation}-01",
        "attestation": {"subjects": [f"drn:fauxlack:user:demo:u{caller}"],
                        "agent": "scout", "invocation": invocation},
    }
    data = json.dumps({"apiVersion": "dekopon.dev/broker/v1alpha2", "request": request}).encode()
    reader, writer = socket.socketpair()
    source, feeder = socket.socketpair()
    with socket.socket(socket.AF_UNIX) as broker, reader, writer, source, feeder:
        broker.settimeout(30)
        reader.settimeout(5)
        broker.connect("broker.sock")
        frame = struct.pack(">I", len(data)) + data
        descriptors = [writer.fileno()]
        if rows:
            descriptors.insert(0, source.fileno())
            feeder.sendall(("\n".join(rows) + "\n").encode())
        feeder.close()
        sent = socket.send_fds(broker, [frame], descriptors)
        source.close()
        broker.sendall(frame[sent:])
        writer.close()
        with broker.makefile("rb") as stream:
            size, = struct.unpack(">I", stream.read(4))
            response = json.loads(stream.read(size))["response"]
        assert response["type"] == "ran", response
        with reader.makefile("rb") as stdout:
            return response["outcome"], stdout.read()


def check(server, caller, argv, expected, rows=()):
    server.calls.clear()
    outcome, output = run(caller, argv, rows)
    if expected == "ungranted":
        assert outcome["type"] == "rendered" and outcome["status"] == 127, outcome
        assert "decide.ask isn't granted" in outcome["stderr"], outcome
        assert not output and not server.calls
    elif expected == "denied":
        result = outcome["result"]
        assert result["outcome"] == "Denied" and result["error"] == "denied", result
        assert not output and not server.calls
    elif rows:
        assert outcome["result"]["outcome"] == "Succeeded", outcome
        assert [json.loads(line) for line in output.splitlines()] == [
            dict(choice=expected, backend="openrouter", model=MODEL,
                 probabilities={"yes": 0.75, "no": 0.25}, row=row) for row in rows
        ]
        calls = []
        for batch in (rows[:32], rows[32:]):
            state = {f"r{i}": row for i, row in enumerate(batch, 1)}
            questions = {key: {"type": "noul", "instructions": f"{QUESTION}\nAnswer for row {key} only."}
                         for key in state}
            calls.append((f"localhost:{server.server_port}", "/api/v1/decisions", True, {
                "model": MODEL, "provider": {"data_collection": "deny", "zdr": True},
                "questions": questions, "state": {"rows": state},
            }))
        assert server.calls == calls, server.calls
    else:
        assert outcome["result"]["outcome"] == "Succeeded", outcome
        choose = argv == CHOOSE
        backend = "openrouter-jev" if choose else "openrouter"
        assert json.loads(output) == dict(choice=expected, backend=backend, model=MODEL)
        question = {
            "type": "choice",
            "instructions": "Choose the best matching label for the supplied evidence." if choose else QUESTION,
            "criteria": {"retry": "retry", "stop": "stop"} if choose else {"reply": "reply", "ignore": "ignore"},
        }
        assert server.calls == [(f"localhost:{server.server_port}", "/api/v1/decisions", True, {
            "model": MODEL, "provider": {"data_collection": "deny", "zdr": True},
            "questions": {"decision": question},
            "state": {"records": [dict(FACT, exitStatus=None)]} if choose else TEXT,
        })], server.calls
    print(caller, "decide", argv[0], expected, f"({len(server.calls)} POST)")


def serve(server, cases):
    command = ["dekopon-brokerd", "--config", "broker.yaml"]
    with subprocess.Popen(command, stdout=subprocess.DEVNULL) as broker:
        try:
            deadline = time.monotonic() + 60
            while not Path("broker.sock").exists():
                if broker.poll() is not None or time.monotonic() >= deadline:
                    raise RuntimeError("broker failed to start")
                time.sleep(0.05)
            for case in cases:
                check(server, *case)
        finally:
            broker.terminate()
            try:
                broker.wait(timeout=10)
            except subprocess.TimeoutExpired:
                broker.kill()


def exercise(server):
    config = (HERE / "broker.yaml").read_text().replace("uid: 10001", f"uid: {os.getuid()}")
    key_path = json.dumps(str(Path.cwd() / "key"))
    secrets = (HERE / "secrets.yaml").read_text().replace("/run/decide/key", key_path)
    policy = (HERE / "choose.cedar").read_text()
    Path("key").write_text(KEY)
    Path("policy.cedar").write_text(policy)
    Path("secrets.yaml").write_text(secrets)
    Path("broker.yaml").write_text(config)
    subprocess.run(["dekopon-brokerd", "check", "--materialized", "broker.yaml"], check=True, timeout=60)

    host = f"localhost:{server.server_port}"
    config = config.replace("openrouter.ai", host) + f"""
http:
  nonPublicHttps: [{host}]
  extraCABundles: [{json.dumps(str(Path.cwd() / "ca.pem"))}]
"""
    Path("broker.yaml").write_text(config)
    Path("secrets.yaml").write_text(secrets.replace("openrouter.ai", host))
    print("Choose only")
    serve(server, [("pilot", CHOOSE, "retry"), ("pilot", ASK, "ungranted")])

    print("With ask.cedar")
    Path("policy.cedar").write_text(policy + (HERE / "ask.cedar").read_text())
    serve(server, [
        ("pilot", ASK, "reply"), ("pilot", LIST, "yes", ROWS),
        ("observer", CHOOSE, "retry"), ("observer", ASK, "ungranted"),
    ])

    print("Different destination")
    with socket.create_server(("127.0.0.1", 0)) as other:
        url = f"https://localhost:{other.getsockname()[1]}"
        Path("broker.yaml").write_text(config.replace("https://" + host, url))
        serve(server, [("pilot", CHOOSE, "denied")])
        assert not select.select([other], [], [], 0)[0], "unexpected connection to second port"


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run without -O so the example can check the results")
    os.umask(0o077)
    component = Path("decide-provider.wasm").resolve(strict=True)
    with tempfile.TemporaryDirectory() as work, chdir(work), Loopback(("127.0.0.1", 0), Decisions) as server:
        shutil.copyfile(component, component.name)
        subprocess.run([
            "openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256",
            "-nodes", "-days", "1", "-subj", "/CN=localhost", "-addext", "subjectAltName=DNS:localhost",
            "-addext", "basicConstraints=critical,CA:FALSE", "-keyout", "tls.key", "-out", "ca.pem",
        ], check=True, timeout=10)
        server.tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        server.tls.load_cert_chain("ca.pem", "tls.key")
        server.calls = []
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            exercise(server)
        finally:
            server.shutdown()
            thread.join()
