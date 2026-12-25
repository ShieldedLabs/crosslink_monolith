#!/usr/bin/env python3
"""Owned-node UDP blackhole recorder and independent finite-trace checker. No replies."""
import argparse
import hashlib
import ipaddress
import json
from pathlib import Path
import selectors
import socket
import time


def ip(value):
    address = ipaddress.ip_address(value)
    return str(address.ipv4_mapped or address) if address.version == 6 else str(address)


def write(file, row):
    file.write(json.dumps(row, sort_keys=True, separators=(",", ":")) + "\n")
    file.flush()


def record(args):
    ports = [int(port) for port in args.ports.split(",")]
    assert len(set(ports)) == len(ports) and all(1024 <= p <= 65535 for p in ports)
    allowed = {ip(a) for a in args.allowed_client.split(",")}
    magic = bytes.fromhex(args.magic_prefix)
    assert len(magic) == 6 and 1 <= args.seconds <= 900
    selector = selectors.DefaultSelector()
    sockets = []
    with open(args.output, "x", encoding="utf-8") as file:
        write(file, {"kind": "header", "schema": 1, "public_ip": ip(args.public_ip),
                     "ports": ports, "allowed_clients": sorted(allowed), "magic_prefix": magic.hex()})
        try:
            for port in ports:
                sock = socket.socket(socket.AF_INET6 if ":" in args.bind else socket.AF_INET, socket.SOCK_DGRAM)
                sock.bind((args.bind, port))
                sock.setblocking(False)
                sockets.append(sock)
                selector.register(sock, selectors.EVENT_READ, port)
            print("BLACKHOLE_READY", args.output, flush=True)
            end = time.monotonic() + args.seconds
            while time.monotonic() < end:
                for key, _ in selector.select(min(0.2, max(0, end - time.monotonic()))):
                    packet, source = key.fileobj.recvfrom(4096)
                    if ip(source[0]) not in allowed:
                        continue
                    row = {"kind": "packet", "port": key.data, "source_ip": ip(source[0]),
                           "source_port": source[1], "monotonic_ns": time.monotonic_ns(),
                           "wall_ns": time.time_ns()}
                    if packet.startswith((b"BLACKHOLE_START ", b"BLACKHOLE_END ")):
                        try:
                            fields = packet.decode("ascii").split()
                            if len(fields) != 3 or not fields[1] or not all(c in "0123456789abcdef" for c in fields[1]):
                                continue
                            seed = int(fields[2])
                            if not 0 <= seed < 6:
                                continue
                        except (UnicodeDecodeError, ValueError):
                            continue
                        row.update(kind="start" if fields[0] == "BLACKHOLE_START" else "end",
                                   run_id=fields[1], seed=seed)
                    else:
                        row.update(raw_hex=packet.hex(), sha256=hashlib.sha256(packet).hexdigest(),
                                   magic=packet.startswith(magic), length=len(packet))
                    write(file, row)
                    if file.tell() > 64 * 1024 * 1024:
                        write(file, {"kind": "recorder_limit", "limit_bytes": 64 * 1024 * 1024})
                        return  # bounded artifact; checker cannot pass without end markers
            write(file, {"kind": "recorder_end", "monotonic_ns": time.monotonic_ns()})
        finally:
            selector.close()
            for sock in sockets:
                sock.close()


def check_data(manifest, client, traces, count, best_effort, packet_control=False):
    assert manifest["schema"] == 1 and 3 <= count <= 6
    assert count <= 4 or best_effort, "strict90 rejects more than four configured seed places"
    seeds = manifest["seeds"][:count]
    assert len(seeds) == count
    endpoints = {(ip(seed["ip"]), seed["port"]) for seed in seeds}
    assert len(endpoints) == count
    groups = {str(ipaddress.ip_network(f"{ip(seed['ip'])}/" + ("16" if ipaddress.ip_address(ip(seed['ip'])).version == 4 else "32"), strict=False)) for seed in seeds}
    assert len(groups) >= 3
    run = manifest["run_id"]
    magic = bytes.fromhex(manifest["magic_prefix"])
    assert len(magic) == 6
    starts = [r for r in client if r["event"] == "start"]
    ends = [r for r in client if r["event"] == "end"]
    assert len(starts) == len(ends) == 1
    assert client[0]["event"] == "start" and client[-1]["event"] == "end"
    start, end = starts[0], ends[0]
    assert start["run_id"] == end["run_id"] == run and start["seed_count"] == count
    assert start["best_effort"] == best_effort
    assert bool(start.get("control_only", False)) == packet_control
    floors = (0, 0, 0) if packet_control else (27, 11, 16)
    assert (start["held"], start["ordinary"], start["finalizer_address_eligible"],
            start["outbound"], start["pending_limit"], start["seed_cap"]) == floors + (32, 256, 4)
    assert end["samples"] > 100
    if not packet_control:
        assert end["observed_reserved"]
    samples = [r for r in client if r["event"] == "sample"]
    assert samples and all(r["held"] == r["fresh_proofs"] == floors[0] and r["pending_seeds"] <= (count if packet_control else min(4, count)) for r in samples)
    tables = {}
    for rows in traces:
        header = rows[0]
        assert header["kind"] == "header" and header["schema"] == 1
        assert header["magic_prefix"] == magic.hex()
        for port in header["ports"]:
            endpoint = (ip(header["public_ip"]), port)
            assert endpoint not in tables, "duplicate recorder endpoint"
            tables[endpoint] = [r for r in rows[1:] if r.get("port") == port]
    results = []
    for index, seed in enumerate(seeds):
        assert len(bytes.fromhex(seed["key"])) == 32
        rows = tables[(ip(seed["ip"]), seed["port"])]
        begun = [r for r in rows if r["kind"] == "start" and r["run_id"] == run and r["seed"] == index]
        ended = [r for r in rows if r["kind"] == "end" and r["run_id"] == run and r["seed"] == index]
        assert len(begun) == len(ended) == 1, f"seed{index}: exact start/end markers required"
        left, right = begun[0]["monotonic_ns"], ended[0]["monotonic_ns"]
        assert right > left
        seen, fresh, repeated = set(), [], 0
        for row in rows:
            if row["kind"] != "packet" or not left <= row["monotonic_ns"] <= right:
                continue
            assert row["source_ip"] == begun[0]["source_ip"]
            raw = bytes.fromhex(row["raw_hex"])
            assert len(raw) == row["length"] < 4096
            assert hashlib.sha256(raw).hexdigest() == row["sha256"]
            assert raw.startswith(magic) and row["magic"], f"seed{index}: unexpected packet family"
            if raw in seen:
                repeated += 1
            else:
                seen.add(raw)
                fresh.append(row["monotonic_ns"])
        assert len(fresh) >= 2 and repeated > 0, f"seed{index}: no fresh/retransmit distinction"
        assert fresh == sorted(fresh), "recorder timestamps regressed"
        gaps = [b - a for a, b in zip([left] + fresh, fresh + [right])]
        results.append({"seed": index, "endpoint": f"{ip(seed['ip'])}:{seed['port']}",
                        "fresh": len(fresh), "repeated": repeated,
                        "max_observed_gap_ns": max(gaps), "marker_window_ns": right-left,
                        "within_90": max(gaps) <= 90_000_000_000})
    within = all(row["within_90"] for row in results)
    assert best_effort or packet_control or within, "conditional strict90 failed on observed receiver intervals"
    return {"schema": 1, "run_id": run, "mode": "packet_control" if packet_control else ("best_effort" if best_effort else "conditional_strict"),
            "class_floors_verified": not packet_control,
            "remote_fresh_delivery_observed": True, "all_observed_within_90": within,
            "max_client_service_gap_ns": end["max_service_gap_ns"], "seeds": results,
            "scope": "finite receiver-local intervals; start/end are remote marker arrivals; no general WAN deadline"}


def check(args):
    read = lambda path: [json.loads(line) for line in Path(path).read_text().splitlines() if line]
    result = check_data(json.loads(Path(args.manifest).read_text()), read(args.client),
                        [read(path) for path in args.recorders], args.count, args.best_effort, args.packet_control)
    rendered = json.dumps(result, sort_keys=True, indent=2) + "\n"
    if args.output:
        with open(args.output, "x", encoding="utf-8") as file:
            file.write(rendered)
    print(rendered, end="")


def selftest(_args):
    import copy
    magic = bytes.fromhex("010203040506")
    manifest = {"schema": 1, "run_id": "ab12", "magic_prefix": magic.hex(),
                "seeds": [{"ip": f"45.{i+1}.1.1", "port": 43000, "key": f"{i+1:02x}"*32} for i in range(5)]}
    client = [{"event": "start", "run_id": "ab12", "seed_count": 3, "best_effort": False,
               "held": 27, "ordinary": 11, "finalizer_address_eligible": 16, "outbound": 32,
               "pending_limit": 256, "seed_cap": 4},
              {"event": "sample", "held": 27, "fresh_proofs": 27, "pending_seeds": 3},
              {"event": "end", "run_id": "ab12", "samples": 101, "observed_reserved": True,
               "max_service_gap_ns": 123}]
    traces = []
    for index in range(5):
        rows = [{"kind": "header", "schema": 1, "public_ip": f"45.{index+1}.1.1", "ports": [43000],
                 "magic_prefix": magic.hex(), "allowed_clients": ["192.0.2.99"]},
                {"kind": "start", "run_id": "ab12", "seed": index, "port": 43000,
                 "source_ip": "192.0.2.99", "monotonic_ns": 0}]
        for seconds, suffix in [(1, 1), (2, 1), (31, 2), (32, 2), (45, 1)]:
            raw = magic + bytes([index, suffix])
            rows.append({"kind": "packet", "port": 43000, "source_ip": "192.0.2.99",
                         "monotonic_ns": seconds*1_000_000_000, "raw_hex": raw.hex(),
                         "sha256": hashlib.sha256(raw).hexdigest(), "length": len(raw), "magic": True})
        rows.append({"kind": "end", "run_id": "ab12", "seed": index, "port": 43000,
                     "source_ip": "192.0.2.99", "monotonic_ns": 61_000_000_000})
        traces.append(rows)
    result = check_data(manifest, client, traces, 3, False)
    assert all(row["fresh"] == 2 and row["repeated"] == 3 for row in result["seeds"])
    checks = 1
    def rejected(m=manifest, c=client, t=traces, count=3, best=False):
        nonlocal checks
        try:
            check_data(m, c, t, count, best)
        except (AssertionError, KeyError):
            checks += 1
        else:
            raise AssertionError("negative control passed")
    bad = copy.deepcopy(traces); bad[0][2]["sha256"] = "00"*32; rejected(t=bad)
    bad = copy.deepcopy(traces); bad[0].pop(); rejected(t=bad)
    bad = copy.deepcopy(traces); bad[0][-1]["monotonic_ns"] = 140_000_000_000; rejected(t=bad)
    best_client = copy.deepcopy(client); best_client[0]["best_effort"] = True
    assert not check_data(manifest, best_client, bad, 3, True)["all_observed_within_90"]; checks += 1
    bad = copy.deepcopy(traces); bad[0][2]["magic"] = False; rejected(t=bad)
    bad = copy.deepcopy(traces); bad[0][2]["source_ip"] = "192.0.2.1"; rejected(t=bad)
    bad_client = copy.deepcopy(client); bad_client[1]["held"] = 28; rejected(c=bad_client)
    rejected(count=5)
    five_client = copy.deepcopy(client); five_client[0]["seed_count"] = 5; five_client[0]["best_effort"] = True
    assert check_data(manifest, five_client, traces, 5, True)["all_observed_within_90"]; checks += 1
    print(f"blackhole checker selftest: {checks} controls passed (fabricated data only)")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    recorder = commands.add_parser("record")
    recorder.add_argument("--bind", default="0.0.0.0")
    recorder.add_argument("--public-ip", required=True)
    recorder.add_argument("--ports", required=True)
    recorder.add_argument("--allowed-client", required=True)
    recorder.add_argument("--magic-prefix", required=True)
    recorder.add_argument("--output", required=True)
    recorder.add_argument("--seconds", type=int, default=300)
    recorder.set_defaults(run=record)
    checker = commands.add_parser("check")
    checker.add_argument("--manifest", required=True)
    checker.add_argument("--client", required=True)
    checker.add_argument("--recorders", nargs="+", required=True)
    checker.add_argument("--count", type=int, default=5)
    checker.add_argument("--best-effort", action="store_true")
    checker.add_argument("--packet-control", action="store_true")
    checker.add_argument("--output")
    checker.set_defaults(run=check)
    controls = commands.add_parser("selftest")
    controls.set_defaults(run=selftest)
    args = parser.parse_args()
    args.run(args)


if __name__ == "__main__":
    main()
