"""Run the Decisions commands through a disposable broker on Unix."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager, ExitStack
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
from urllib.parse import urlsplit

HERE = Path(__file__).resolve().parent
COMPONENT = HERE.parents[1] / "decide-provider.wasm"
KEY = "offline-placeholder"
MODEL = "typesafe/jev-1.13"
ASK_MODEL = "typesafe/jev-1.16"
JEV_MODELS = (MODEL, ASK_MODEL)
LUNA = "openai/gpt-6-luna-decisions"
MODELS = (*JEV_MODELS, LUNA, "google/gemini-decision-2", "liquid/d1.3-ultra")
FACT = dict(tool="bash", outcome="failure", ageMs=17, bytes=512, pinned=False)
QUESTION = "What does this need?"
TEXT = "Is the build green?"
CHOOSE = ["choose", json.dumps({
    "backend": "openrouter-jev", "model": MODEL, "evidence": [FACT],
    "labels": ["retry", "stop"], "requireProbabilities": False,
})]
LIST = ["ask", "--question", QUESTION]
ASK = LIST + ["--answer", "reply", "--answer", "ignore", "--text", TEXT]
ROWS = [f"Build {n} passed" for n in range(1, 201)]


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
        if self.headers["Host"] != f"localhost:{self.server.server_port}":
            self.send_error(400)
            return
        if self.server.check_key and self.headers.get_all("Authorization") != ["Bearer " + KEY]:
            self.send_error(401)
            return
        status, body, headers = self.server.reply(self.path, self.rfile.read(length))
        self.send_response(status)
        self.send_header("Content-Length", str(len(body)))
        for name, value in headers.items():
            self.send_header(name, value)
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


@contextmanager
def loopback(work, reply, check_key):
    with Loopback(("127.0.0.1", 0), Decisions) as server:
        subprocess.run([
            "openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256",
            "-nodes", "-days", "1", "-subj", "/CN=localhost", "-addext", "subjectAltName=DNS:localhost",
            "-addext", "basicConstraints=critical,CA:FALSE", "-keyout", "tls.key", "-out", "ca.pem",
        ], cwd=work, check=True, timeout=10)
        server.tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        server.tls.load_cert_chain(work / "ca.pem", work / "tls.key")
        server.reply = reply
        server.check_key = check_key
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            yield f"https://localhost:{server.server_port}"
        finally:
            server.shutdown()
            thread.join()


def write_private(path, text):
    path.touch(mode=0o600)
    path.write_text(text)


@contextmanager
def broker(component, models, key_file, endpoint, *, check_key=False, base_url=None):
    """Yield a socket path. endpoint is an HTTPS origin or reply(path, bytes) -> status, bytes, headers."""
    with ExitStack() as stack:
        work = Path(stack.enter_context(tempfile.TemporaryDirectory(dir="/tmp")))
        shutil.copyfile(component, work / "decide-provider.wasm").chmod(0o600)
        config = (HERE / "broker.yaml").read_text().replace("uid: 10001", f"uid: {os.getuid()}")
        secrets = (HERE / "secrets.yaml").read_text()
        policy = (HERE / "choose.cedar").read_text()
        if models is not None:
            policy += (HERE / "ask.cedar").read_text() + f"""
@id("ask-models")
forbid(principal, action == Dekopon::Action::"decide.ask", resource)
when {{ context has request }}
unless {{ context.request has body && context.request.body has model &&
          {json.dumps(models)}.contains(context.request.body.model) }};
"""
        write_private(work / "policy.cedar", policy)
        key_path = json.dumps(str(Path(key_file).absolute()))
        if models is None:
            write_private(work / "secrets.yaml", secrets.replace("/run/decide/key", key_path))
            write_private(work / "broker.yaml", config)
            subprocess.run(["dekopon-brokerd", "check", "--materialized", "broker.yaml"],
                           cwd=work, check=True, timeout=60)

        if callable(endpoint):
            endpoint = stack.enter_context(loopback(work, endpoint, check_key))
            config += f"""
http:
  nonPublicHttps: [{urlsplit(endpoint).netloc}]
  extraCABundles: [{json.dumps(str(work / "ca.pem"))}]
"""
        host = urlsplit(endpoint).netloc
        config = config.replace("https://openrouter.ai", json.dumps(base_url or endpoint))
        config = config.replace("[openrouter.ai]", json.dumps([host]))
        secrets = secrets.replace("[openrouter.ai]", json.dumps([host]))
        write_private(work / "broker.yaml", config)
        write_private(work / "secrets.yaml", secrets.replace("/run/decide/key", key_path))
        sock = work / "broker.sock"
        with subprocess.Popen(["dekopon-brokerd", "--config", "broker.yaml"],
                              cwd=work, stdout=subprocess.DEVNULL) as process:
            try:
                deadline = time.monotonic() + 60
                while not sock.exists():
                    if process.poll() is not None or time.monotonic() >= deadline:
                        raise RuntimeError("broker failed to start")
                    time.sleep(0.05)
                yield sock
            finally:
                process.terminate()
                try:
                    process.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    process.kill()


def feed(stream, data):
    with stream:
        try:
            stream.sendall(data)
        except (BrokenPipeError, ConnectionResetError):
            # A command can reject its input before consuming the whole pipe.
            pass


def run(sock, argv, stdin=None, caller="pilot"):
    """Run decide with optional stdin bytes and return (exit code, stdout bytes, stderr text)."""
    invocation = os.urandom(8).hex()
    request = {
        "operation": "run", "word": "decide", "argv": [{"text": a} for a in argv],
        "invocation": invocation, "streams": {"stdin": stdin is not None}, "sendsRemaining": 0,
        "traceParent": f"00-{os.urandom(16).hex()}-{invocation}-01",
        "attestation": {"subjects": [f"drn:fauxlack:user:demo:u{caller}"],
                        "agent": "scout", "invocation": invocation},
    }
    data = json.dumps({"apiVersion": "dekopon.dev/broker/v1alpha2", "request": request}).encode()
    reader, writer = socket.socketpair()
    source, feeder = socket.socketpair()
    with socket.socket(socket.AF_UNIX) as control, reader, writer, source, feeder:
        for stream in (control, reader, feeder):
            stream.settimeout(70)
        control.connect(str(sock))
        frame = struct.pack(">I", len(data)) + data
        descriptors = [writer.fileno()]
        if stdin is not None:
            descriptors.insert(0, source.fileno())
        sent = socket.send_fds(control, [frame], descriptors)
        writer.close()
        control.sendall(frame[sent:])
        # The broker can block writing stdout before it sends its control reply.
        with ThreadPoolExecutor(2) as pool, reader.makefile("rb") as stdout, control.makefile("rb") as stream:
            sending = pool.submit(feed, feeder, stdin) if stdin is not None else None
            reading = pool.submit(stdout.read)
            size, = struct.unpack(">I", stream.read(4))
            response = json.loads(stream.read(size))["response"]
            # macOS can drop unread input on early close, but a rejected pipe must unblock the feeder.
            source.close()
            output = reading.result()
            if sending:
                sending.result()
    if response["type"] != "ran":
        raise RuntimeError(response)
    outcome = response["outcome"]
    match outcome["type"]:
        case "rendered":
            return outcome["status"], outcome["stdout"].encode(), outcome["stderr"]
        case "refused":
            error = outcome["error"]
            return 2 if error["code"] == "usage" else 1, output, error["message"]
        case "invoked":
            result = outcome["result"]
            if result["outcome"] == "Succeeded":
                return 0, output, ""
            detail = result.get("detail")
            return result.get("exitStatus", 1), output, detail["message"] if detail else result["error"]
        case _:
            raise RuntimeError(outcome)


class Fixture:
    def __init__(self):
        self.calls = []
        self.mode = None

    def __call__(self, path, raw):
        body = json.loads(raw)
        self.calls.append(body)
        assert path == "/api/v1/decisions"
        assert len(raw) <= 16384, len(raw)
        if self.mode == "slow" and len(self.calls) == 1:
            time.sleep(46)
        if self.mode == "busy" and len(self.calls) == 2:
            return 429, b'{"error":{"message":"busy"}}', {"Retry-After": "30"}
        answers = {}
        for key, question in body["questions"].items():
            if self.mode == "busy" and key == "r17":
                answers[key] = {"type": "refusal"}
            elif question["type"] == "noul":
                answers[key] = {"type": "noul", "noul": 0.75}
            else:
                choice = next(label for label in ("retry", "reply", "pass") if label in question["criteria"])
                answers[key] = {"type": "choice", "choice": choice}
        return 200, json.dumps({"model": body["model"], "answers": answers}).encode(), {}


def pipe(rows):
    return ("\n".join(rows) + "\n").encode()


def check_rows(calls, rows, model=ASK_MODEL, question=QUESTION, criteria=None, batch_size=32):
    batches = (rows[i:i + batch_size] for i in range(0, len(rows), batch_size))
    for body, batch in zip(calls, batches, strict=True):
        kind = {"type": "choice", "criteria": criteria} if criteria else {"type": "noul"}
        questions = {f"r{i}": dict(kind, instructions=f"{question}\nThe row: {row}")
                     for i, row in enumerate(batch, 1)}
        assert body == {"model": model, "questions": questions,
                        "state": "Each question carries its own row. Judge each row alone.",
                        "provider": {"data_collection": "deny", "zdr": True}}


def probes(sock, fixture=None):
    rows = ["Build passed", "Build failed", "Build still running"]
    meanings = {"pass": "Build succeeded", "fail": "Build failed", "wait": "Build is incomplete"}
    failed = False
    for model in MODELS:
        for batch, criteria in [(rows, None), (rows, meanings), (ROWS[:32], None)]:
            question = "What is the build status?" if criteria else "Did the build pass?"
            argv = ["ask", "--model", model, "--question", question]
            for label, meaning in (criteria or {}).items():
                argv.extend(["--answer", f"{label}={meaning}"])
            try:
                status, out, err = run(sock, argv, pipe(batch))
                lines = [json.loads(line) for line in out.splitlines()]
                ok = status == 0 and len(lines) == len(batch) and all(
                    isinstance(line, dict) and "choice" in line and not line.get("refused") for line in lines)
            except (OSError, RuntimeError, ValueError, struct.error) as exc:
                ok, err = False, str(exc)
            failed |= not ok
            label = "choice" if criteria else "yes/no"
            result = "ok" if ok else " ".join(err.splitlines()) or "missing or declined answer"
            if fixture and (ok or fixture.calls):
                assert len(fixture.calls) == 1, (model, label, err, len(fixture.calls))
                check_rows(fixture.calls, batch, model, question, criteria)
                fixture.calls.clear()
                result += " (1 POST)"
            print(model, label, len(batch), result, flush=True)
    return int(failed)


def exercise(key_file):
    fixture = Fixture()
    calls = fixture.calls

    def start(models, **kwargs):
        return broker(COMPONENT, models, key_file, fixture, check_key=True, **kwargs)

    def check(name, argv, posts, rows=None, status=0, error="", *, caller="pilot", mode=None, batch_size=32):
        calls.clear()
        fixture.mode = mode
        code, out, err = run(sock, argv, None if rows is None else pipe(rows), caller)
        print(caller, "decide", argv[0], name, f"({len(calls)} POST)", flush=True)
        assert code == status and error in err, (code, err)
        assert len(calls) == posts, (len(calls), err)
        if not posts:
            assert not out
        elif rows is not None:
            check_rows(calls, rows[:32] if mode == "slow" else rows, batch_size=batch_size)
            printed = rows[:32] if mode else rows
            for i, (line, row) in enumerate(zip(out.splitlines(), printed, strict=True), 1):
                if row.startswith("{"):
                    assert line.endswith(b',"row":' + row.encode() + b'}')
                    row = json.loads(row)
                expected = dict(backend="openrouter", model=ASK_MODEL, row=row)
                if mode == "busy" and i == 17:
                    expected.update(refused=True, reason="the model declined this row")
                else:
                    expected.update(choice="yes", probabilities={"yes": 0.75, "no": 0.25})
                assert json.loads(line) == expected
        else:
            choose = argv == CHOOSE
            backend = "openrouter-jev" if choose else "openrouter"
            model = MODEL if choose else ASK_MODEL
            assert json.loads(out) == dict(choice=name, backend=backend, model=model)
            question = {
                "type": "choice",
                "instructions": "Choose the best matching label for the supplied evidence." if choose else QUESTION,
                "criteria": {"retry": "retry", "stop": "stop"} if choose else {"reply": "reply", "ignore": "ignore"},
            }
            assert calls == [{
                "model": model, "provider": {"data_collection": "deny", "zdr": True},
                "questions": {"decision": question},
                "state": {"records": [dict(FACT, exitStatus=None)]} if choose else TEXT,
            }]

    print("Choose only")
    with start(None) as sock:
        check("retry", CHOOSE, 1)
        check("ungranted", ASK, 0, status=127, error="decide.ask isn't granted")

    print("With ask.cedar")
    with start(JEV_MODELS) as sock:
        check("reply", ASK, 1)
        check("yes", LIST, 2, ROWS[:40])
        check("retry", CHOOSE, 1, caller="observer")
        check("ungranted", ASK, 0, status=127, error="decide.ask isn't granted", caller="observer")
        check("200 rows", LIST, 7, ROWS)
        check("JSON objects", LIST, 1, ['{ "p":0.12345, "e":1e-7 }', '{"a":[null]}',
                                        '{"n":123456789012345678901234567890}'])
        # Together the first two rows exceed the limit after JSON escaping.
        large = ['"' * 4176, '\\' * 4176 + "x"] + ["é" * 5000] * 30
        check("escaped rows and large output", LIST, 32, large, batch_size=1)
        check("decline then 429", LIST, 2, ROWS[:64], 75,
              "429: busy. Try again after 30 seconds. 32 of 64 rows are printed: start again at row 33", mode="busy")
        check("too long", LIST, 0, ROWS[:32] + ["é" * 8192], 2, "row 33 is too long")
        check("empty", LIST, 0, ROWS[:32] + [""], 2, "row 33 is empty")
        check("too many requests", LIST, 0, ["x" * 800] * 1000, 2, "1,000 rows need 56 requests")
        check("unlisted model", LIST + ["--model", LUNA], 0, ROWS[:1], 1, "decision egress denied")
        check("46-second reply", LIST, 1, ROWS[:64], 124,
              "decision request timed out. 32 of 64 rows are printed: start again at row 33", mode="slow")

    print("Different destination")
    with socket.create_server(("127.0.0.1", 0)) as other:
        with start([MODEL], base_url=f"https://localhost:{other.getsockname()[1]}") as sock:
            check("denied", CHOOSE, 0, status=1, error="decision egress denied")
            assert not select.select([other], [], [], 0)[0], "unexpected connection to second port"

    with start(MODELS) as sock:
        return probes(sock, fixture)


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--live", action="store_true", help="spend OpenRouter credits on 15 synthetic calls")
    parser.add_argument("--key-file", type=Path, help="private key file for the broker (required with --live)")
    args = parser.parse_args()
    if args.live:
        if args.key_file is None:
            parser.error("--live requires --key-file FILE")
        with broker(COMPONENT, MODELS, args.key_file, "https://openrouter.ai") as sock:
            return probes(sock)
    if args.key_file is not None:
        parser.error("--key-file is only used with --live")
    if not __debug__:
        parser.error("run without -O so the example can check the results")
    with tempfile.TemporaryDirectory() as work:
        key = Path(work) / "key"
        write_private(key, KEY)
        return exercise(key)


if __name__ == "__main__":
    raise SystemExit(main())
