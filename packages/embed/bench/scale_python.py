# The plainest Python equivalents of the rows `scale.ts` times: microseconds a
# member at N members (default 10,000). Needs only Python 3.
#   python3 bench/scale_python.py 10000 > python.json
# and hand the file to `scale.ts --python python.json`.
import json, random, sys, timeit
from functools import reduce

N = int(sys.argv[1]) if len(sys.argv) > 1 else 10000
xs = [ord(c) for c in "ABCDEFGHIJ" * (N // 10)]
ts = list("ABCDEFGHIJ" * (N // 10))
rs = [{"Name": "Deal", "Stage": "Open", "Amount": 5} for _ in range(N)]
rs20 = [dict({"Name": "Deal", "Stage": "Open", "Amount": 5}, **{f"F{i}": f"value {i}" for i in range(17)}) for _ in range(N)]
ps = list(zip(xs, xs))
big = "Deal 1234," * N
deals = [{"Name": f"Deal {i+1}", "Stage": ["Open", "Won", "Lost", "Open", "Open"][i % 5], "Amount": (i * 37) % 1000 + 10} for i in range(N)]
m2 = xs[: int(round(N ** 0.5))]
m3 = xs[: int(round(N ** (1 / 3)))]

def inc(x):
    return x + 1

def inc2(x):
    return inc(x) + 1

def key_find(ps, k):
    for a, b in ps:
        if a == k:
            return b
    return None

ops = {
    "map": lambda: [x + 1 for x in xs],
    "filter": lambda: [x for x in xs if x % 2 == 0],
    "reduce": lambda: reduce(lambda c, x: c + x, xs, 0),
    "List.indexMap": lambda: [x + i for i, x in enumerate(xs)],
    "List.scan": lambda: list(__import__("itertools").accumulate(xs)),
    "List.flatMap": lambda: [y for x in xs for y in [x]],
    "Number.range (fold)": lambda: reduce(lambda c, i: c + i, range(N), 0),
    "Number.sort": lambda: sorted(xs),
    "Number.sort by key": lambda: sorted(rs, key=lambda r: r["Amount"]),
    "Text.sort": lambda: sorted(ts),
    "count": lambda: len(xs),
    "List.includes (absent)": lambda: 999 in xs,
    "first(filter) find one": lambda: next((x for x in xs if x == 74), None),
    "List.keyFind (absent)": lambda: key_find(ps, 999),
    "List.flat two lists": lambda: xs + xs,
    "List.compact add one": lambda: xs + [1],
    "List.take half": lambda: xs[: N // 2],
    "List.reverse": lambda: xs[::-1],
    "List.distinct": lambda: list(dict.fromkeys(xs)),
    "List.groupBy": lambda: [g.setdefault(str(x), []).append(x) for g in [{}] for x in xs] and None,
    "List.zip": lambda: list(zip(xs, xs)),
    "List.shuffle": lambda: random.Random(1).sample(xs, len(xs)),
    "Number.sum": lambda: sum(xs),
    "Number.largest": lambda: max(xs),
    "Text.split": lambda: big.split(","),
    "Text.join": lambda: ",".join(ts),
    "List.repeat": lambda: [1] * N,
    "walk WHERE": lambda: len([d for d in deals if d["Amount"] > 500]),
    "walk ORDER BY": lambda: max(d["Amount"] for d in deals),
    "walk ORDER BY LIMIT 10": lambda: sorted(deals, key=lambda d: -d["Amount"])[:10],
    "EXISTS (none match)": lambda: any(d["Amount"] > 5000 for d in deals),
    "only pick": lambda: [d for d in deals if d["Name"] == "Deal 7"],
    "map 2 deep": lambda: [[a + b for b in m2] for a in m2],
    "map 3 deep": lambda: [[[a + b + c for c in m3] for b in m3] for a in m3],
    "filter then map": lambda: [x * 2 for x in xs if x % 2 == 0],
    "fold builds list (List.compact)": lambda: reduce(lambda acc, x: acc + [x], xs, [0]),
    "fold builds text (interpolation)": lambda: reduce(lambda acc, t: f"{acc}{t}", ts, ""),
    "map calls a function": lambda: [inc(x) for x in xs],
    "map calls a function calling a function": lambda: [inc2(x) for x in xs],
    "map reads a field (3 fields)": lambda: [r["Amount"] for r in rs],
    "map reads a field (20 fields)": lambda: [r["Amount"] for r in rs20],
    "map identity (numbers)": lambda: [x for x in xs],
}
members = {"map 2 deep": len(m2) ** 2 + len(m2), "map 3 deep": len(m3) ** 3 + len(m3) ** 2 + len(m3)}
out = {}
for name, f in ops.items():
    t = timeit.Timer(f)
    loops, _ = t.autorange()
    best = min(t.repeat(repeat=5, number=loops)) / loops
    out[name] = best * 1e6 / members.get(name, N)
print(json.dumps({"n": N, "python": sys.version.split()[0], "perMemberUs": out}))
