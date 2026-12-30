import json
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer

token, reply = sys.argv[1:]


class Model(BaseHTTPRequestHandler):
    used = False

    def log_message(self, *args):
        pass

    def reject(self):
        print("rejected", flush=True)
        self.send_error(403)

    def do_POST(self):
        if (Model.used or self.path != "/v1/responses" or
                self.headers.get("Authorization") != "Bearer " + token):
            self.reject()
            return
        Model.used = True
        length = int(self.headers["Content-Length"])
        if length <= 0 or length > 1024 * 1024:
            self.reject()
            return
        text = self.rfile.read(length).decode("utf-8")
        body = json.loads(text)
        if (body["model"] != "swdf-test" or "first-of-two" not in text or
                any(key in text for key in ["last-twenty", "penultimate", "none-left",
                                             "includes-current", "private-AC-", "bad-boundary"]) or
                any("spawn_agent" in tool.get("name", "") or "subagent" in tool.get("name", "")
                    for tool in body["tools"])):
            self.reject()
            return
        item = dict(type="message", status="completed", id="msg_fixed", role="assistant",
                    phase="final_answer", content=[dict(type="output_text", text=reply, annotations=[])])
        response = dict(id="resp_fixed", object="response", model=body["model"],
                        status="completed", output=[item],
                        usage=dict(input_tokens=100, output_tokens=10, total_tokens=110))
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()

        def emit(name, **data):
            event = {"type": name, **data}
            self.wfile.write(f"event: {name}\ndata: {json.dumps(event)}\n\n".encode())

        emit("response.created", response=dict(response, output=[], status="in_progress"))
        emit("response.output_item.added", output_index=0, item=dict(item, content=[], status="in_progress"))
        emit("response.output_text.delta", item_id=item["id"], output_index=0, content_index=0, delta=reply)
        emit("response.output_item.done", item=item, output_index=0)
        emit("response.completed", response=response)
        print("accepted", flush=True)


with HTTPServer(("0.0.0.0", 8080), Model) as server:
    print("ready", flush=True)
    server.serve_forever()
