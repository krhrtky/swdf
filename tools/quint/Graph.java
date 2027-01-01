// TLC 1.7.4 の ActionItemList は同一パッケージからしか参照できない。
package tlc2.tool.impl;

import java.io.BufferedWriter;
import java.io.FileDescriptor;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.OutputStreamWriter;
import java.nio.charset.StandardCharsets;
import java.util.ArrayDeque;
import java.util.HashMap;
import java.util.Map;
import java.util.StringJoiner;

import tla2sany.semantic.LevelConstants;
import tla2sany.semantic.OpApplNode;
import tla2sany.semantic.SemanticNode;
import tlc2.tool.Action;
import tlc2.tool.IActionItemList;
import tlc2.tool.INextStateFunctor;
import tlc2.tool.TLCState;
import tlc2.tool.coverage.CostModel;
import tlc2.util.Context;
import tlc2.util.FP64;
import tlc2.value.impl.BoolValue;
import tlc2.value.impl.FcnLambdaValue;
import tlc2.value.impl.FcnRcdValue;
import tlc2.value.impl.IntValue;
import tlc2.value.impl.RecordValue;
import tlc2.value.impl.SetEnumValue;
import tlc2.value.impl.StringValue;
import tlc2.value.impl.TupleValue;
import tlc2.value.impl.Value;
import util.ToolIO;

public final class Graph extends Tool implements INextStateFunctor {
    private record State(TLCState value, String json) {}
    private record Call(OpApplNode node, Context context) {}

    private final Map<Long, State> visited = new HashMap<>();
    private final ArrayDeque<State> queue = new ArrayDeque<>();
    private final ArrayDeque<Call> path = new ArrayDeque<>();
    private final StringBuilder edges = new StringBuilder();

    private Graph(String module, String config) {
        super(module, config);
        if (hasStateOrActionConstraints() || hasSymmetry() || getViewSpec() != null) {
            throw new IllegalArgumentException("Expected an unrestricted state graph");
        }
    }

    public static void main(String[] args) throws IOException {
        if (args.length != 2) {
            throw new IllegalArgumentException("Expected module and configuration names without extensions");
        }
        System.setOut(System.err);
        ToolIO.out = System.err;
        FP64.Init();
        try (var out = new BufferedWriter(new OutputStreamWriter(
                new FileOutputStream(FileDescriptor.out), StandardCharsets.UTF_8))) {
            new Graph(args[0], args[1]).write(out);
        }
    }

    private void write(BufferedWriter out) throws IOException {
        var initial = getInitStates();
        if (initial.isEmpty()) {
            throw new IllegalStateException("No initial states");
        }
        var init = new StringJoiner(",", "{\"init\":[", "]}\n");
        for (int i = 0; i < initial.size(); i++) {
            init.add(visit(initial.elementAt(i)));
        }
        out.write(init.toString());

        // getActions() で選択肢を展開すると、呼び出し元の操作名と引数が失われる。
        var step = getNextStateSpec();
        while (!queue.isEmpty()) {
            var from = queue.removeFirst();
            edges.setLength(0);
            getNextStates(step, step.pred, ActionItemList.Empty, step.con, from.value(),
                    TLCState.Empty.createEmpty(), this, step.cm);
            out.write("{\"state\":");
            out.write(from.json());
            out.write(",\"edges\":[");
            out.write(edges.toString());
            out.write("]}\n");
        }
    }

    private String visit(TLCState state) {
        if (!state.allAssigned()) {
            throw new IllegalStateException("Unassigned variables " + state.getUnassigned());
        }
        long fingerprint = state.fingerPrint();
        var known = visited.get(fingerprint);
        if (known != null) {
            if (!known.value().equals(state)) {
                throw new IllegalStateException("Different states share a TLC fingerprint");
            }
            return known.json();
        }
        var fields = new StringJoiner(",", "{", "}");
        for (var variable : state.getVars()) {
            var name = variable.getName();
            var value = (Value) state.lookup(name);
            String encoded = getRootName().equals("MCTransactions") && name.toString().equals("t")
                    ? variant(value) : json(value);
            fields.add(quote(name.toString()) + ":" + encoded);
        }
        var node = new State(state, fields.toString());
        visited.put(fingerprint, node);
        queue.addLast(node);
        return node.json();
    }

    @Override
    public Object addElement(TLCState from, Action action, TLCState to) {
        var calls = new StringJoiner(",", "[", "]");
        for (var call : path) {
            var args = new StringJoiner(",", "[", "]");
            args.add(quote(call.node().getOperator().getName().toString()));
            for (var arg : call.node().getArgs()) {
                args.add(json((Value) eval(arg, call.context(), from)));
            }
            calls.add(args.toString());
        }
        if (!edges.isEmpty()) {
            edges.append(',');
        }
        edges.append('[').append(calls).append(',').append(visit(to)).append(']');
        return this;
    }

    @Override
    public Object addElement(TLCState state) {
        throw new IllegalStateException("Transition without a source");
    }

    @Override
    protected TLCState getNextStatesAppl(Action action, OpApplNode node, ActionItemList rest,
            Context context, TLCState from, TLCState to, INextStateFunctor out, CostModel cm) {
        var op = node.getOperator();
        boolean record = op.getKind() == UserDefinedOpKind && op.getLevel() == LevelConstants.ActionLevel
                && !op.getName().toString().startsWith("__QUINT_LAMBDA");
        if (record) {
            path.addLast(new Call(node, context));
        }
        try {
            return getNextStatesApplImpl(action, node, rest, context, from, to, out, cm);
        } finally {
            if (record) {
                path.removeLast();
            }
        }
    }

    private static String quote(String text) {
        var result = new StringBuilder("\"");
        for (int i = 0; i < text.length(); i++) {
            char c = text.charAt(i);
            if (c == '"' || c == '\\') {
                result.append('\\').append(c);
            } else if (c < 32) {
                result.append(String.format("\\u%04x", (int) c));
            } else {
                result.append(c);
            }
        }
        return result.append('"').toString();
    }

    // Apalache は直和型と要素が一つの Map をどちらも関数として出力する。
    private static String variant(Value value) {
        if (!(value.toFcnRcd() instanceof FcnRcdValue f) || f.size() != 1
                || !(f.getDomainAsValues()[0] instanceof StringValue tag)) {
            throw new IllegalArgumentException("Invalid transaction variant " + value);
        }
        return "{\"tag\":" + json(tag) + ",\"value\":" + json(f.values[0]) + "}";
    }

    private static String json(Value value) {
        return switch (value) {
            case BoolValue b -> Boolean.toString(b.val);
            case IntValue n -> Integer.toString(n.val);
            case StringValue s -> quote(s.val.toString());
            case RecordValue record -> {
                var fields = new StringJoiner(",", "{", "}");
                for (int i = 0; i < record.names.length; i++) {
                    fields.add(quote(record.names[i].toString()) + ":" + json(record.values[i]));
                }
                yield fields.toString();
            }
            case TupleValue tuple -> {
                var items = new StringJoiner(",", "[", "]");
                for (var item : tuple.elems) {
                    items.add(json(item));
                }
                yield items.toString();
            }
            case FcnLambdaValue f -> json(f.toFcnRcd());
            case FcnRcdValue f -> {
                var pairs = new StringJoiner(",", "{\"#map\":[", "]}");
                var keys = f.getDomainAsValues();
                for (int i = 0; i < keys.length; i++) {
                    pairs.add("[" + json(keys[i]) + "," + json(f.values[i]) + "]");
                }
                yield pairs.toString();
            }
            default -> {
                if (!(value.toSetEnum() instanceof SetEnumValue set)) {
                    throw new IllegalArgumentException("Unsupported TLC value " + value.getClass());
                }
                var items = new StringJoiner(",", "{\"#set\":[", "]}");
                for (var item : set.elems.toArray()) {
                    items.add(json(item));
                }
                yield items.toString();
            }
        };
    }

    // FastTool は final のため、操作名の記録以外は同じ TLC の実装へ委譲する。
    @Override
    protected TLCState getNextStates(Action a, SemanticNode p, ActionItemList rest, Context c,
            TLCState s, TLCState t, INextStateFunctor out, CostModel cm) {
        return getNextStatesImpl(a, p, rest, c, s, t, out, cm);
    }

    @Override
    protected TLCState processUnchanged(Action a, SemanticNode p, ActionItemList rest, Context c,
            TLCState s, TLCState t, INextStateFunctor out, CostModel cm) {
        return processUnchangedImpl(a, p, rest, c, s, t, out, cm);
    }

    @Override
    public Value eval(SemanticNode p, Context c, TLCState s, TLCState t, int ctl, CostModel cm) {
        return evalImpl(p, c, s, t, ctl, cm);
    }

    @Override
    protected Value evalAppl(OpApplNode p, Context c, TLCState s, TLCState t, int ctl, CostModel cm) {
        return evalApplImpl(p, c, s, t, ctl, cm);
    }

    @Override
    protected Value setSource(SemanticNode p, Value value) {
        return value;
    }

    @Override
    public TLCState enabled(SemanticNode p, IActionItemList rest, Context c,
            TLCState s, TLCState t, CostModel cm) {
        return enabledImpl(p, (ActionItemList) rest, c, s, t, cm);
    }

    @Override
    protected TLCState enabledAppl(OpApplNode p, ActionItemList rest, Context c,
            TLCState s, TLCState t, CostModel cm) {
        return enabledApplImpl(p, rest, c, s, t, cm);
    }

    @Override
    protected TLCState enabledUnchanged(SemanticNode p, ActionItemList rest, Context c,
            TLCState s, TLCState t, CostModel cm) {
        return enabledUnchangedImpl(p, rest, c, s, t, cm);
    }
}
