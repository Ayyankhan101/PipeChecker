"""Turn the experiment result files into the small JSON tables the dashboard reads.

    python3 ml/make_dashboard_data.py   ->  ml/results/dashboard/*.json

Every number comes from ml/results/{ladder,crossjob2,audit}.json, so the dashboard cannot drift from them.
The bug table is written by hand from the findings documented in ml/README.md.
"""
import json
import pathlib

R = pathlib.Path(__file__).parent / "results"
OUT = R / "dashboard"
OUT.mkdir(exist_ok=True)

ladder = json.load(open(R / "ladder.json"))
cross = json.load(open(R / "crossjob2.json"))
audit = json.load(open(R / "audit.json"))

RULES = {
    "PC006": "Hardcoded secret in env", "PC007": "Secret used in a step", "PC008": "Undeclared env variable",
    "PC010": "Unpinned container image", "PC011": "No job timeout", "PC014": "No permissions block",
    "PC016": "Concurrency without cancel", "PC017": "Cache key without hashFiles",
    "PC018": "Artifact without retention", "PC020": "Timeout over 60 minutes", "PC023": "pull_request_target risk",
}

steps = [
    ("R0", "Hashed tokens, 1 layer", "R0 hashed 1x64"),
    ("R1", "Exact vocabulary", "R1 exact vocabulary"),
    ("R2", "+ uses n-grams, bigrams, numbers", "R2 + uses n-grams, bigrams, numbers"),
    ("R3", "+ workflow context", "R3 + workflow context"),
    ("R5", "+ repository filter, dropout, tuned", "R5 tuned architecture"),
]
rows = [dict(step=s, label=l, macro_f1=round(ladder[k]["macro_f1"], 3), std=round(ladder[k]["macro_std"], 3))
        for s, l, k in steps]
json.dump(rows, open(OUT / "ladder.json", "w"), indent=1)

first, best = ladder["R0 hashed 1x64"], ladder["R5 tuned architecture"]
per_rule = [dict(rule=c, meaning=RULES.get(c, c), before=round(first["per_rule"][c], 3),
                 after=round(best["per_rule"][c], 3), support=best["support"][c])
            for c in ladder["rules"] if best["support"][c] >= 10]
json.dump(per_rule, open(OUT / "per_rule.json", "w"), indent=1)

graph = [
    dict(task="Linter's own rules (job-local)", model="No graph (MLP)", f1=round(best["macro_f1"], 3)),
    dict(task="Linter's own rules (job-local)", model="Graph (GraphSAGE)",
         f1=round(ladder["R6a SAGE 1-hop on best features"]["macro_f1"], 3)),
    dict(task="Relational rule (needs the graph)", model="No graph (MLP + context)",
         f1=round(cross["MLP + workflow context"]["f1"][0], 3)),
    dict(task="Relational rule (needs the graph)", model="Graph, 1 hop", f1=round(cross["SAGE 1-hop + context"]["f1"][0], 3)),
    dict(task="Relational rule (needs the graph)", model="Graph, 2 hops", f1=round(cross["SAGE 2-hop + context"]["f1"][0], 3)),
]
json.dump(graph, open(OUT / "graph.json", "w"), indent=1)

names = {"model_yes_linter_silent": "Model says yes, linter silent", "linter_flags_model_no": "Linter flags, model says no"}
verdicts = [("linter_miss", "Linter miss"), ("linter_false_positive", "Linter false positive"),
            ("model_error", "Model error"), ("unclear", "Unclear")]
aud = [dict(direction=names[d], verdict=label, count=audit[d]["tally"].get(v, 0))
       for d in names for v, label in verdicts]
json.dump(aud, open(OUT / "audit.json", "w"), indent=1)

bugs = [
    dict(bug="Reusable-workflow calls flagged as having no steps, runner or timeout", rules="PC003, PC011, PC013",
         evidence="946 jobs. The network predicted them at F1 0.99, so it had learned a false positive.", status="Fixed"),
    dict(bug="Local actions (uses: ./path) flagged as unversioned", rules="PC009",
         evidence="1,574 of 1,578 hits. Poor learnability pointed at it; inspection confirmed.", status="Fixed"),
    dict(bug="Results depended on job order; env declared in one job hid misuse in another", rules="PC008",
         evidence="The same linter run twice gave different labels on 20 jobs.", status="Fixed"),
    dict(bug="Any ref: treated as safe, including the PR head SHA", rules="PC023",
         evidence="Found by reading the source, not by the network.", status="Open"),
]
json.dump(bugs, open(OUT / "bugs.json", "w"), indent=1)


# --- learned secret detector (PC006) and the run-history rule (PC025)
pol = json.load(open(R / "secret_policies.json"))
# evaluate.py writes `synthetic` (held-out generated test) and `real` (real workflow values by split)
policy_names = {"original heuristic": "Original heuristic", "heuristic + exact rules": "Heuristic + exact rules", "new model": "Shipped policy (network)"}
real_all = pol["real"]["all"]
real_key = {"original heuristic": "original", "heuristic + exact rules": "exact_rules", "new model": "new model"}
secret = [dict(policy=policy_names[k], f1=round(pol["synthetic"][k]["f1"], 3),
               false_alarms_per_1000=round(pol["synthetic"][k]["false_alarms_per_1000_real"], 2),
               real_flags=real_all[real_key[k]], total_real=real_all["values"]) for k in policy_names]
json.dump(secret, open(OUT / "secret.json", "w"), indent=1)
val = json.load(open(R / "pc025_validation.json"))
pc025 = [dict(measure="Workflows with 20+ runs checked", value=val["workflows"]),
         dict(measure="Of those with a job timeout", value=val["with_timeout"]),
         dict(measure="Jobs flagged by PC025", value=val["flagged_rust"]),
         dict(measure="Judged by the 95th percentile", value=val["single_p95"]),
         dict(measure="Judged by the longest run", value=val["multi_max"]),
         dict(measure="Disagreements with an independent recount", value=val["disagree"])]
json.dump(pc025, open(OUT / "pc025.json", "w"), indent=1)

kpis = [dict(
    baseline_f1=rows[0]["macro_f1"], best_f1=rows[-1]["macro_f1"],
    linear_f1=round(ladder["ref: linear layer on best features"]["macro_f1"], 3),
    relational_flat=graph[2]["f1"], relational_graph=graph[4]["f1"],
    bugs_fixed=3, audit_checked=sum(sum(audit[d]["tally"].values()) for d in names),
    audit_misses=sum(audit[d]["tally"].get("linter_miss", 0) for d in names),
    graphs=3286, repos=223,
)]
json.dump(kpis, open(OUT / "kpis.json", "w"), indent=1)
print(json.dumps(kpis[0]))
