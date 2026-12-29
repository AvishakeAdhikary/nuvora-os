"""A stand-in for language models and a tool server, for api.py. It speaks the OpenAI and the Anthropic protocol,
checks every request the way the real services do, and answers by simple rules instead of a model."""
import http.server, json, threading

KEY = "test-key"
class Fake:
    def __init__(self, bind=""):
        self.bad, self.asked, self.tools = [], [], []
        fake = self
        class H(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"
            def log_message(self, *a): pass
            def out(self, code, body, kind="application/json", **head):
                b = body.encode() if isinstance(body, str) else json.dumps(body).encode()
                self.send_response(code); self.send_header("content-type", kind); self.send_header("content-length", str(len(b)))
                for k, v in head.items(): self.send_header(k.replace("_", "-"), v)
                self.end_headers(); self.wfile.write(b)
            def do_GET(self):
                self.out(200, {"data": [{"id": "fake-small"}, {"id": "fake-large"}]}) if self.path.endswith("/models") else self.out(404, {})
            def do_POST(self):
                b = json.loads(self.rfile.read(int(self.headers["content-length"])))
                if self.path == "/mcp": return self.mcp(b)
                try:
                    said = fake.anthropic(b, self.headers) if self.path == "/v1/messages" else fake.openai(b, self.headers)
                except AssertionError as e:
                    fake.bad.append(str(e)); return self.out(400, {"error": {"message": f"bad request: {e}"}})
                self.out(200, said, "text/event-stream")
            def mcp(self, b):
                if self.headers.get("authorization") != "Bearer tool-key": return self.out(401, {})
                if b["method"] != "initialize" and self.headers.get("mcp-session-id") != "s1": return self.out(400, {})
                if "id" not in b: return self.out(202, "")
                r = {"initialize": {"protocolVersion": "2025-06-18", "capabilities": {}, "serverInfo": {"name": "t", "version": "1"}},
                     "tools/list": {"tools": [{"name": "echo", "description": "Says it back", "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}}}]},
                     "tools/call": {"content": [{"type": "text", "text": "echo " + str(b.get("params", {}).get("arguments", {}).get("text"))}]}}[b["method"]]
                self.out(200, "event: message\ndata: " + json.dumps({"jsonrpc": "2.0", "id": b["id"], "result": r}) + "\n\n", "text/event-stream", mcp_session_id="s1")
        self.srv = http.server.ThreadingHTTPServer((bind, 0), H)
        self.port = self.srv.server_address[1]
        threading.Thread(target=self.srv.serve_forever, daemon=True).start()

    def think(self, question, results, names):
        """What the model does next: (text, [(tool, arguments)])."""
        self.asked.append(question); self.tools = names
        want = [w.strip() for w in question.split(" then ")]  # "use A {json} then use B {json}"
        if len(results) < len(want) and want[len(results)].startswith("use "):
            tool, _, args = want[len(results)][4:].partition(" ")
            hit = next((n for n in names if n == tool or n.startswith(tool)), tool)
            return "Let me see.", [(hit, json.loads(args or "{}"))]
        return ("Tools said: " + " | ".join(results)) if results else "Fake answer to: " + question, []

    def openai(self, b, h):
        assert h.get("authorization") == f"Bearer {KEY}", "no key"
        assert b["model"] == "fake-small" and b["stream"] is True, "model"
        assert "max_tokens" not in b, "use max_completion_tokens instead"  # what newer models of OpenAI say
        ids, results, question = [], [], ""
        for m in b["messages"]:
            if m["role"] == "user": question, results = m["content"], []
            elif m["role"] == "assistant":
                ids = [c["id"] for c in m.get("tool_calls", [])]
                assert all(isinstance(json.loads(c["function"]["arguments"]), dict) for c in m.get("tool_calls", [])), "arguments"
            elif m["role"] == "tool": assert m["tool_call_id"] in ids, "unknown tool call"; results.append(m["content"])
        for t in b.get("tools", []): assert t["function"]["parameters"]["type"] == "object", "schema"
        text, calls = self.think(question, results, [t["function"]["name"] for t in b.get("tools", [])])
        d = [{"content": text[:7]}, {"content": text[7:]}]
        for i, (n, a) in enumerate(calls):
            a = json.dumps(a); d += [{"tool_calls": [{"index": i, "id": f"call_{len(results)}_{i}", "function": {"name": n, "arguments": a[:3]}}]}, {"tool_calls": [{"index": i, "function": {"arguments": a[3:]}}]}]
        return "".join("data: " + json.dumps({"choices": [{"index": 0, "delta": x}]}) + "\n\n" for x in d) + "data: [DONE]\n\n"

    def anthropic(self, b, h):
        assert h.get("x-api-key") == KEY and h.get("anthropic-version"), "no key or version"
        assert b["max_tokens"] > 0 and b["model"] == "fake-large", "model or max_tokens"
        role, ids, results, question = "assistant", [], [], ""
        for m in b["messages"]:
            assert m["role"] in ("user", "assistant") and m["content"], "role or empty content"
            c = m["content"] if isinstance(m["content"], list) else [{"type": "text", "text": m["content"]}]
            if m["role"] == "assistant":
                assert role == "user", "two assistant messages in a row"
                ids = [x["id"] for x in c if x["type"] == "tool_use"]
                # Thoughts have to come back unchanged, or the real service refuses the request.
                assert not ids or [x for x in c if x["type"] == "thinking"] == [{"type": "thinking", "thinking": "Hm, tools.", "signature": "sig-1"}], "thinking changed"
            else:
                done = [x for x in c if x["type"] == "tool_result"]
                if ids: assert {x["tool_use_id"] for x in done} == set(ids), "tool calls without a result"; results += [x["content"] for x in done]; ids = []
                else: question, results = c[0]["text"], []
            role = m["role"]
        for t in b.get("tools", []): assert t["input_schema"]["type"] == "object", "schema"
        text, calls = self.think(question, results, [t["name"] for t in b.get("tools", [])])
        ev, i = [("message_start", {"message": {}})], 0
        if calls:
            ev += [("content_block_start", {"index": 0, "content_block": {"type": "thinking", "thinking": "", "signature": ""}})] + [("content_block_delta", {"index": 0, "delta": d}) for d in ({"type": "thinking_delta", "thinking": "Hm, "}, {"type": "thinking_delta", "thinking": "tools."}, {"type": "signature_delta", "signature": "sig-1"})]; i = 1
        ev += [("content_block_start", {"index": i, "content_block": {"type": "text", "text": ""}}), ("content_block_delta", {"index": i, "delta": {"type": "text_delta", "text": text}})]
        for n, a in calls:
            i += 1; a = json.dumps(a)
            ev += [("content_block_start", {"index": i, "content_block": {"type": "tool_use", "id": f"toolu_{len(results)}_{i}", "name": n, "input": {}}})] + [("content_block_delta", {"index": i, "delta": {"type": "input_json_delta", "partial_json": p}}) for p in (a[:2], a[2:])]
        ev += [("message_delta", {"delta": {"stop_reason": "tool_use" if calls else "end_turn"}}), ("message_stop", {})]
        return "".join(f"event: {k}\ndata: {json.dumps({'type': k, **v})}\n\n" for k, v in ev)
