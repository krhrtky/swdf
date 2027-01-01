"""Compile the finite Quint state machines to Rust. Requires Quint 0.35.1."""
import argparse
import hashlib
import json
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
TARGET = ROOT / "src/quint/generated.rs"
OPS = set((
    "Set Tup Rec List Map variant contains exclude iadd igt ilt ilte igte intersect "
    "item union with append get imul indices isub length nth size to powerset set "
    "setOfMaps subseteq iuminus"
).split())
HIGHER = {"exists", "forall", "filter", "map", "mapBy"}


def snake(name):
    return re.sub(r"(?<!^)(?=[A-Z])", "_", name).lower()


def local(name):
    return "_" if name == "_" else "q_" + snake(name.lstrip("_"))


def literal(value):
    if isinstance(value, list):
        return 'V::op("Set", vec![' + ", ".join(map(literal, value)) + "])"
    return f"V::from({json.dumps(value, ensure_ascii=False)})"


def constants(path):
    result = {}
    for name, value in re.findall(r"^\s*(?:CONSTANTS?\s+)?(\w+)\s*=\s*(.+)$", path.read_text(), re.M):
        if value.startswith("{"):
            value = "[" + value[1:-1] + "]"
        result[name] = json.loads(value.replace("FALSE", "false").replace("TRUE", "true"))
    return result


class Compiler:
    def __init__(self, modules):
        declarations = [d for m in modules for d in m["declarations"]]
        self.fields = [d["name"] for d in declarations if d["kind"] == "var"]
        self.defs = {d["name"]: d for d in declarations if d["kind"] == "def"}
        self.params = {d["name"] for d in declarations if d["kind"] == "const"}
        self.actions = [n for n, d in self.defs.items() if d["qualifier"] == "action"]
        self.scope = set()
        self.receiver = "self"

    def value(self, x):
        k = x["kind"]
        if k in {"int", "str", "bool"}:
            return literal(x["value"])
        if k == "name":
            name = x["name"]
            if name in self.scope:
                return f"{local(name)}.clone()"
            if name in self.fields:
                return f"{self.receiver}.{snake(name)}.clone()"
            if name in self.params or name in self.defs:
                return f"{self.receiver}.{snake(name)}()"
            raise ValueError(name)
        if k == "let":
            d = x["opdef"]
            return f'{{ let {local(d["name"])} = {self.value(d["expr"])}; {self.bound(d["name"], x["expr"], self.value)} }}'
        if k != "app":
            raise ValueError(x)
        op, args = x["opcode"], x["args"]
        if op in HIGHER:
            collection, function = args
            param, = function["params"]
            body = self.bound(param["name"], function["expr"], self.value)
            return f'({self.value(collection)}).higher("{op}", |{local(param["name"])}| {body})'
        items = list(map(self.value, args))
        if op in {"and", "or"}:
            join = " && " if op == "and" else " || "
            return "V::from(" + join.join(f"({v}).truth()" for v in items) + ")"
        if op == "implies":
            return f"V::from(!({items[0]}).truth() || ({items[1]}).truth())"
        if op in {"eq", "neq"}:
            sign = "==" if op == "eq" else "!="
            return f"V::from({items[0]} {sign} {items[1]})"
        if op == "not":
            return f"V::from(!({items[0]}).truth())"
        if op == "ite":
            return f"if ({items[0]}).truth() {{ {items[1]} }} else {{ {items[2]} }}"
        if op == "field":
            return f'({items[0]}).field({json.dumps(args[1]["value"])})'
        if op in OPS:
            return f'V::op("{op}", vec![{", ".join(items)}])'
        if op in self.defs:
            return f'{self.receiver}.{snake(op)}({", ".join(items)})'
        raise ValueError(f"unsupported Quint operator {op}")

    def bound(self, name, expr, emit):
        outer = self.scope
        self.scope = outer | {name}
        result = emit(expr)
        self.scope = outer
        return result

    def action(self, x):
        if x["kind"] == "let":
            d = x["opdef"]
            name, expr = d["name"], d["expr"]
            body = self.bound(name, x["expr"], self.action)
            if d["qualifier"] == "nondet":
                if expr.get("opcode") != "oneOf":
                    raise ValueError(expr)
                choices = self.value(expr["args"][0])
                return f"branch(paths, ({choices}).elements(), |paths, {local(name)}| {{\n{body}\n}});"
            return f"let {local(name)} = {self.value(expr)};\n{body}"
        op = x.get("opcode", x.get("name"))
        args = x.get("args", [])
        if op == "actionAll":
            return "\n".join(filter(None, map(self.action, args)))
        if op == "actionAny":
            choices = "\n".join(f"{i} => {{ {self.action(arm)} }}," for i, arm in enumerate(args))
            return f"branch(paths, 0..{len(args)}, |paths, i| match i {{\n{choices}\n_ => unreachable!(),\n}});"
        if op == "matchVariant":
            subject = self.value(args[0])
            arms = []
            for case, fn in zip(args[1::2], args[2::2]):
                name = fn["params"][0]["name"]
                body = self.bound(name, fn["expr"], self.action)
                arms.append(f'"{case["value"]}" => {{let {local(name)} = variant.payload(); {body}}},')
            return "let variant = " + subject + "; match variant.tag() {\n" + "\n".join(arms) + '\n_ => panic!("unknown variant"),\n}'
        if op == "ite":
            return f"if ({self.value(args[0])}).truth() {{\n{self.action(args[1])}\n}} else {{\n{self.action(args[2])}\n}}"
        if op == "assign":
            field = args[0]["name"]
            if args[1].get("name") == field:
                return ""
            return f"for path in &mut *paths {{ path.state.{snake(field)} = {self.value(args[1])}; }}"
        if op in self.actions:
            actual = "".join(", " + self.value(a) for a in args)
            return f"self.apply_{snake(op)}(paths{actual});\nif paths.is_empty() {{ return; }}"
        if self.initializing:
            # Unprimed guards in TLC's INIT constrain the state being initialized.
            self.receiver = "_row.state"
            guard = self.value(x)
            self.receiver = "self"
            return f"paths.retain(|_row| ({guard}).truth());"
        return f"if !({self.value(x)}).truth() {{ paths.clear(); return; }}"

    def definition(self, d):
        name, expr = d["name"], d["expr"]
        params = []
        if expr["kind"] == "lambda":
            params = [p["name"] for p in expr["params"]]
            expr = expr["expr"]
        self.scope = set(params)
        self.initializing = name == "init"
        method = snake(name)
        if d["qualifier"] == "action":
            args = "".join(", " + local(p) for p in params)
            public = 'r#move' if method == 'move' else method
            return f'action!({public}, apply_{method}, "{name}", |self, paths{args}| {{\n{self.action(expr)}\n}});'
        sig = "".join(", " + local(p) + ": V" for p in params)
        return f'pub fn {method}(&self{sig}) -> V {{ {self.value(expr)} }}'

    def machine(self, modules, name, config, entries):
        required = self.params - config.keys()
        if name == "Replay":
            required.remove("Trace")
        if required:
            raise ValueError(f"{name}: missing {required}")
        if len(self.fields) != len(set(self.fields)):
            raise ValueError(f"{name}: repeated state variable")
        methods = [f"pub fn {snake(key)}(&self) -> V {{ {literal(v)} }}" for key, v in config.items()]
        methods += [f'{snake(m["name"])}_definitions!();' for m in modules]
        methods += [self.definition(d) for d in entries]
        actions = self.actions + [d["name"] for d in entries]
        if len(set(actions)) != len(actions) or not {"init", "step"} <= set(actions):
            raise ValueError(f"{name}: repeated action or missing init/step")
        body = "\n        ".join(methods)
        fields = ",\n        ".join(f'{snake(n)}: "{n}"' for n in self.fields)
        return f"""pub mod {snake(name)} {{
    use super::*;
    machine!(init, apply_step, {json.dumps(actions)},
        {fields}
    );
    impl State {{
        {body}
    }}
}}"""


def definitions(name, functions):
    lines = [f"macro_rules! {snake(name)}_definitions {{", "    () => {"]
    for function in functions:
        depth = 2
        for line in function.splitlines():
            if not line:
                continue
            if line.startswith("}"):
                depth -= 1
            lines.append("    " * depth + line)
            if line.endswith("{"):
                depth += 1
    return "\n".join([*lines, "    };", "}"])


def generate():
    version = subprocess.check_output(["quint", "--version"], text=True).strip()
    if version != "0.35.1":
        raise ValueError(f"expected Quint 0.35.1, found {version}")
    output = ["use super::*;"]
    inputs = {Path(__file__).resolve()}
    machines = []
    files = sorted([*ROOT.glob("domain/*/*.qnt"), *ROOT.glob("src/local/*.model/*.qnt")])
    with tempfile.TemporaryDirectory() as directory:
        ir = Path(directory, "module.json")
        for source in files:
            name = source.stem
            if name.startswith("MC"):
                continue
            subprocess.run(["quint", "typecheck", source, f"--out={ir}"], check=True)
            modules = json.loads(ir.read_text())["modules"]
            main = modules[-1]
            if main["name"] != name:
                raise ValueError(source)
            compiler = Compiler(modules)
            if not compiler.fields and not compiler.actions:
                continue
            inputs.add(source)
            config = source.with_name("MCDispatch.cfg" if name == "Replay" else "MC" + name + ".cfg")
            configs = {name: {} if name == "Campaign" else constants(config)}
            if name != "Campaign":
                inputs.add(config)
            if name == "Factory":
                inputs.add(source.with_name("FactorySpots.cfg"))
                configs["FactorySpots"] = constants(source.with_name("FactorySpots.cfg"))
            entries = []
            if "init" not in compiler.actions:
                wrapper = source.with_name("MC" + name + ".qnt")
                inputs.add(wrapper)
                subprocess.run(["quint", "typecheck", wrapper, f"--out={ir}"], check=True)
                declarations = json.loads(ir.read_text())["modules"][-1]["declarations"]
                entries = [d for d in declarations if d.get("qualifier") == "action"]
            defs = [
                compiler.definition(d) for d in main["declarations"]
                if d["kind"] == "def" and d["qualifier"] not in {"run", "temporal"}
                and d["name"] not in configs[name]
            ]
            output.append(definitions(name, defs))
            for model, cfg in configs.items():
                machines.append(compiler.machine(modules, model, cfg, entries))
    sources = [
        f'    ("{p.relative_to(ROOT).as_posix()}", "{hashlib.sha256(p.read_bytes()).hexdigest()}"),'
        for p in sorted(inputs)
    ]
    output.insert(1, "pub const SOURCES: &[(&str, &str)] = &[\n" + "\n".join(sources) + "\n];")
    return "\n\n".join(output + machines) + "\n"


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    result = generate()
    if args.check:
        if result != TARGET.read_text():
            raise SystemExit("Quint and Rust differ. Run python3 tools/quint/generate.py")
    else:
        TARGET.write_text(result)
