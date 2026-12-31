"""Join signed outputs across a complete single-height execution, then specialize Lean.

Input and Lean seats are zero-based. TLA+ and the choices parser use one-based seats.
Only validated nonnegative integers and fixed constructors enter the generated Lean.
"""

from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from choices.replay import project, require
from checks import ROOT

sys.path.insert(0, str(ROOT / "tenderlink/formal"))
import check_lean


def execution(text, faulty=()):
    changes = []
    choices = project(text, history=changes)
    first = changes[0]
    weights = first["weights"]
    seats = set(range(1, len(weights)+1))
    bad = {i+1 for i in faulty}
    require(bad <= seats and len(faulty) == len(bad), "invalid faulty seat list")
    require(3 * sum(weights[i-1] for i in bad) <= sum(weights), "fault weight exceeds a third")
    last, signed, events = {}, set(), []

    def key(v):
        return v["signer"], v["round"], v["phase"], v["value"]

    for c in changes:
        n = c["me"]
        require(c["height"] == first["height"] and c["weights"] == weights, "height or roster changed")
        require(n in seats - bad, "unexpected signer")
        if n in last:
            require(c["start"] == last[n], "discontinuous local signing history")
        else:
            require(c["start"][:2] == (0, "PreRound"), "capture begins mid-round")
        last[n] = c["end"]
        for v in c["table"] + c.get("proof", []):
            require(v["signer"] in bad or key(v) in signed, "no earlier signature for counted vote")
        if "signed" in c:
            v = c["signed"]
            signed.add(key(v))
            events.append(dict(v, prior=c.get("prior")))
        if "output" in c:
            events.append(dict(c["output"], phase="D", signer=n, prior=None))
    require(last.keys() == seats - bad, "missing correct engine")
    return dict(weights=weights, faulty=sorted(bad), events=events), choices


def natural(n):
    require(type(n) is int and n >= 0, "expected natural number")
    return str(n)


def event(v):
    n, r = natural(v["signer"]-1), natural(v["round"])
    x = f'(some {natural(v["value"])})' if v["value"] else "none"
    t = "none" if v["prior"] is None else f'(some {natural(v["prior"])})'
    return {"E": f".enter {n} {r}", "V": f".prevote {n} {r} {x} {t}",
            "C": f".precommit {n} {r} {x}", "D": f'.output {r} {natural(v["value"])}'}[v["phase"]]


def example(trace, i, accepted=True):
    def numbers(xs):
        return "[" + ", ".join(map(natural, xs)) + "]"

    seats = numbers(x-1 for x in trace["faulty"])
    # Round zero is the initial state of the proof. Later entries must increase.
    steps = ",\n  ".join(event(v) for v in trace["events"] if v["phase"] != "E" or v["round"])
    expectation = "true" if accepted else "false"
    result = f"""
def roster{i} : Roster := ⟨{numbers(trace["weights"])}, {seats}⟩
def log{i} : List Event := [
  {steps}]
theorem checked{i} : accepts roster{i} log{i} = {expectation} := by decide +kernel
#print axioms checked{i}
"""
    if accepted:
        result += f"""
theorem agrees{i} {{r s a b : Nat}} (x : Event.output r a ∈ log{i}) (y : Event.output s b ∈ log{i}) :
    a = b := signed_agreement checked{i} x y
#print axioms agrees{i}
"""
    return result


def module(examples):
    return ("import signed_replay\nopen Tenderlink.Replay\nset_option maxRecDepth 8192\n"
            "set_option maxHeartbeats 2000000\n" +
            "".join(example(log, i, expected) for i, (log, expected) in enumerate(examples)))


def prove(examples):
    check_lean.check(["signed_replay"],
                     (module(examples[i:i+5]) for i in range(0, len(examples), 5)))
