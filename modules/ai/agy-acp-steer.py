#!/usr/bin/env python3
"""Transparent ACP stdio shim bridging Tern's `_session/steering` extension
with `agy acp`'s concurrent `session/prompt` mid-turn steering.

Invoked by the wrapped `agy` binary only when `$1 == "acp"`:
    agy-acp-steer.py <real-agy-path> acp [args...]

Protocol behavior:
- On `initialize` response: if `agy` already advertises
  `result._meta.steering.supported == true`, switches to pure passthrough;
  otherwise injects `result._meta.steering.supported = true`.
- On `_session/steering`: if a turn is active, sends a concurrent
  `session/prompt` to `agy` with a synthetic ID, swallows `agy`'s hand-off
  `end_turn` on the superseded ID, replies `{"outcome":"injected"}` to Tern,
  and rewrites the final turn response ID back to Tern's original
  `session/prompt` ID.
- If idle when `_session/steering` arrives: honors
  `idleBehavior == "promptRequired"`, otherwise starts a new turn and replies
  `{"outcome":"startedNewTurn"}`.
- If `agy` returns a JSON-RPC error on the steered `session/prompt` before
  yielding the superseded prompt, rolls back active turn tracking and forwards
  the error to Tern on the steer request ID.
"""

from __future__ import annotations

import json
import signal
import subprocess
import sys
import threading
from dataclasses import dataclass, field
from typing import Any


def _id_key(req_id: Any) -> str:
    return json.dumps(req_id, sort_keys=True, separators=(",", ":"))


def _build_prompt_request(req_id: Any, session_id: str, prompt: Any) -> dict[str, Any]:
    return {
        "jsonrpc": "2.0",
        "id": req_id,
        "method": "session/prompt",
        "params": {
            "sessionId": session_id,
            "prompt": prompt,
        },
    }


@dataclass
class ActiveTurn:
    tern_id: Any  # None for detached startedNewTurn
    agy_id: Any


@dataclass
class SupersededPrompt:
    steer_tern_id: Any
    new_agy_id: Any


@dataclass
class InflightSteer:
    steer_tern_id: Any
    old_agy_id: Any
    session_id: str


@dataclass
class ShimActions:
    to_agy: list[dict[str, Any]] = field(default_factory=list)
    to_tern: list[dict[str, Any]] = field(default_factory=list)


class ShimState:
    """Pure JSON-RPC state machine translating Tern's `_session/steering`
    to `agy acp`'s concurrent `session/prompt`."""

    def __init__(self) -> None:
        self.init_id: Any = None
        self.has_init_id: bool = False
        self.native_steering: bool = False
        self.active_turns: dict[str, ActiveTurn] = {}
        self.superseded: dict[str, SupersededPrompt] = {}
        self.inflight_steers: dict[str, InflightSteer] = {}
        self.next_synth_id: int = 900_000_000

    def _alloc_synth_id(self) -> int:
        self.next_synth_id += 1
        return self.next_synth_id

    def on_tern_msg(self, msg: dict[str, Any]) -> ShimActions:
        out = ShimActions()
        if self.native_steering:
            out.to_agy.append(msg)
            return out

        method = msg.get("method")
        if not isinstance(method, str):
            out.to_agy.append(msg)
            return out

        if method == "initialize":
            if "id" in msg:
                self.init_id = msg["id"]
                self.has_init_id = True
            out.to_agy.append(msg)
            return out

        if method == "session/prompt":
            params = msg.get("params")
            if (
                "id" in msg
                and isinstance(params, dict)
                and isinstance(params.get("sessionId"), str)
            ):
                sid = params["sessionId"]
                rid = msg["id"]
                self.active_turns[sid] = ActiveTurn(tern_id=rid, agy_id=rid)
            out.to_agy.append(msg)
            return out

        if method == "session/close":
            params = msg.get("params")
            if isinstance(params, dict) and isinstance(params.get("sessionId"), str):
                self.active_turns.pop(params["sessionId"], None)
            out.to_agy.append(msg)
            return out

        if method == "_session/steering":
            if "id" not in msg:
                return out
            steer_id = msg["id"]
            params = msg.get("params")
            sid = params.get("sessionId") if isinstance(params, dict) else None
            prompt = params.get("prompt") if isinstance(params, dict) else None

            if not isinstance(sid, str) or prompt is None:
                out.to_tern.append(
                    {
                        "jsonrpc": "2.0",
                        "id": steer_id,
                        "error": {
                            "code": -32602,
                            "message": "steer params require sessionId and prompt",
                        },
                    }
                )
                return out

            meta = params.get("_meta") if isinstance(params, dict) else None
            steering_meta = meta.get("steering") if isinstance(meta, dict) else None
            idle_behavior = (
                steering_meta.get("idleBehavior")
                if isinstance(steering_meta, dict)
                else None
            )

            active = self.active_turns.get(sid)
            if active is not None:
                old_agy_id = active.agy_id
                new_agy_id = self._alloc_synth_id()
                active.agy_id = new_agy_id

                self.superseded[_id_key(old_agy_id)] = SupersededPrompt(
                    steer_tern_id=steer_id,
                    new_agy_id=new_agy_id,
                )
                self.inflight_steers[_id_key(new_agy_id)] = InflightSteer(
                    steer_tern_id=steer_id,
                    old_agy_id=old_agy_id,
                    session_id=sid,
                )
                out.to_agy.append(_build_prompt_request(new_agy_id, sid, prompt))
            elif idle_behavior == "promptRequired":
                out.to_tern.append(
                    {
                        "jsonrpc": "2.0",
                        "id": steer_id,
                        "result": {
                            "outcome": "promptRequired",
                            "reason": "noRunningTurn",
                        },
                    }
                )
            else:
                aid = self._alloc_synth_id()
                self.active_turns[sid] = ActiveTurn(tern_id=None, agy_id=aid)
                out.to_agy.append(_build_prompt_request(aid, sid, prompt))
                out.to_tern.append(
                    {
                        "jsonrpc": "2.0",
                        "id": steer_id,
                        "result": {"outcome": "startedNewTurn"},
                    }
                )
            return out

        out.to_agy.append(msg)
        return out

    def on_agy_msg(self, msg: dict[str, Any]) -> ShimActions:
        out = ShimActions()
        if self.native_steering:
            out.to_tern.append(msg)
            return out

        # Only intercept JSON-RPC responses (`id` present, `method` absent).
        if "method" in msg or "id" not in msg:
            out.to_tern.append(msg)
            return out

        rid = msg["id"]

        # 1. `initialize` response: advertise `_meta.steering.supported = true` unless native.
        if self.has_init_id and rid == self.init_id:
            self.has_init_id = False
            self.init_id = None
            res = msg.get("result")
            if isinstance(res, dict):
                meta = res.get("_meta")
                already_supported = (
                    isinstance(meta, dict)
                    and isinstance(meta.get("steering"), dict)
                    and meta["steering"].get("supported") is True
                )
                if already_supported:
                    self.native_steering = True
                else:
                    if not isinstance(meta, dict):
                        meta = {}
                        res["_meta"] = meta
                    meta["steering"] = {"supported": True}
            out.to_tern.append(msg)
            return out

        rkey = _id_key(rid)

        # 2. Hand-off yield of a superseded `session/prompt`: swallow & ack steer.
        sup = self.superseded.pop(rkey, None)
        if sup is not None:
            self.inflight_steers.pop(_id_key(sup.new_agy_id), None)
            out.to_tern.append(
                {
                    "jsonrpc": "2.0",
                    "id": sup.steer_tern_id,
                    "result": {"outcome": "injected"},
                }
            )
            return out

        # 3. Error on an in-flight steered prompt before hand-off: roll back & surface error.
        if "error" in msg:
            inf = self.inflight_steers.pop(rkey, None)
            if inf is not None:
                self.superseded.pop(_id_key(inf.old_agy_id), None)
                active = self.active_turns.get(inf.session_id)
                if active is not None and active.agy_id == rid:
                    active.agy_id = inf.old_agy_id
                msg["id"] = inf.steer_tern_id
                out.to_tern.append(msg)
                return out

        # 4. Final response for an active turn: rewrite ID back to Tern's original prompt ID.
        matched_sid = next(
            (sid for sid, t in self.active_turns.items() if t.agy_id == rid),
            None,
        )
        if matched_sid is not None:
            active = self.active_turns.pop(matched_sid)
            # Edge case: `new_agy_id` finished before `old_agy_id` yielded.
            inf = self.inflight_steers.pop(rkey, None)
            if inf is not None:
                self.superseded.pop(_id_key(inf.old_agy_id), None)
                out.to_tern.append(
                    {
                        "jsonrpc": "2.0",
                        "id": inf.steer_tern_id,
                        "result": {"outcome": "injected"},
                    }
                )
            if active.tern_id is not None:
                if active.agy_id != active.tern_id:
                    msg["id"] = active.tern_id
                out.to_tern.append(msg)
            return out

        out.to_tern.append(msg)
        return out


def _write_json_line(stream: Any, lock: threading.Lock, obj: dict[str, Any]) -> bool:
    payload = (json.dumps(obj, separators=(",", ":")) + "\n").encode("utf-8")
    with lock:
        try:
            stream.write(payload)
            stream.flush()
            return True
        except OSError:
            return False


def _write_raw(stream: Any, lock: threading.Lock, raw: bytes) -> bool:
    with lock:
        try:
            stream.write(raw)
            stream.flush()
            return True
        except OSError:
            return False


def _run_proxy(real_agy: str, agy_args: list[str]) -> int:
    child = subprocess.Popen(
        [real_agy, *agy_args],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=None,
    )
    assert child.stdin is not None and child.stdout is not None

    def _forward_signal(signum: int, _frame: Any) -> None:
        if child.poll() is None:
            try:
                child.send_signal(signum)
            except OSError:
                pass

    signal.signal(signal.SIGTERM, _forward_signal)
    signal.signal(signal.SIGINT, _forward_signal)

    state = ShimState()
    state_lock = threading.Lock()
    tern_out_lock = threading.Lock()
    agy_in_lock = threading.Lock()
    tern_out = sys.stdout.buffer
    tern_in = sys.stdin.buffer

    def _pump_agy_to_tern() -> None:
        assert child.stdout is not None
        for raw_line in child.stdout:
            trimmed = raw_line.strip()
            if not trimmed:
                continue
            try:
                val = json.loads(trimmed)
            except json.JSONDecodeError:
                if not _write_raw(tern_out, tern_out_lock, raw_line):
                    return
                continue
            if not isinstance(val, dict):
                if not _write_raw(tern_out, tern_out_lock, raw_line):
                    return
                continue
            with state_lock:
                actions = state.on_agy_msg(val)
            for m in actions.to_tern:
                if not _write_json_line(tern_out, tern_out_lock, m):
                    return
            for m in actions.to_agy:
                if not _write_json_line(child.stdin, agy_in_lock, m):
                    return

    reader = threading.Thread(target=_pump_agy_to_tern, daemon=True)
    reader.start()

    try:
        for raw_line in tern_in:
            trimmed = raw_line.strip()
            if not trimmed:
                continue
            try:
                val = json.loads(trimmed)
            except json.JSONDecodeError:
                if not _write_raw(child.stdin, agy_in_lock, raw_line):
                    break
                continue
            if not isinstance(val, dict):
                if not _write_raw(child.stdin, agy_in_lock, raw_line):
                    break
                continue
            with state_lock:
                actions = state.on_tern_msg(val)
            for m in actions.to_agy:
                if not _write_json_line(child.stdin, agy_in_lock, m):
                    break
            for m in actions.to_tern:
                if not _write_json_line(tern_out, tern_out_lock, m):
                    break
    except KeyboardInterrupt:
        pass
    finally:
        with agy_in_lock:
            try:
                child.stdin.close()
            except OSError:
                pass

    reader.join(timeout=5.0)
    return child.wait()


def _self_test() -> None:
    def init(st: ShimState) -> None:
        a = st.on_tern_msg(
            {"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": 1}}
        )
        assert len(a.to_agy) == 1
        b = st.on_agy_msg(
            {"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1, "agentCapabilities": {}}}
        )
        assert b.to_tern[0]["result"]["_meta"]["steering"]["supported"] is True
        assert not st.native_steering

    # 1. Single mid-turn steer
    st = ShimState()
    init(st)
    st.on_tern_msg(
        {
            "jsonrpc": "2.0",
            "id": 2,
            "method": "session/prompt",
            "params": {"sessionId": "s1", "prompt": [{"type": "text", "text": "work"}]},
        }
    )
    s = st.on_tern_msg(
        {
            "jsonrpc": "2.0",
            "id": 3,
            "method": "_session/steering",
            "params": {
                "sessionId": "s1",
                "prompt": [{"type": "text", "text": "steer"}],
                "_meta": {"steering": {"idleBehavior": "promptRequired"}},
            },
        }
    )
    assert not s.to_tern
    assert s.to_agy[0]["method"] == "session/prompt"
    synth = s.to_agy[0]["id"]
    y = st.on_agy_msg({"jsonrpc": "2.0", "id": 2, "result": {"stopReason": "end_turn"}})
    assert y.to_tern == [{"jsonrpc": "2.0", "id": 3, "result": {"outcome": "injected"}}]
    done = st.on_agy_msg(
        {"jsonrpc": "2.0", "id": synth, "result": {"stopReason": "end_turn", "usage": {"totalTokens": 7}}}
    )
    assert done.to_tern[0]["id"] == 2
    assert done.to_tern[0]["result"]["usage"]["totalTokens"] == 7
    assert not st.active_turns

    # 2. Chained steers
    st = ShimState()
    init(st)
    st.on_tern_msg(
        {"jsonrpc": "2.0", "id": 10, "method": "session/prompt", "params": {"sessionId": "s1", "prompt": []}}
    )
    s1 = st.on_tern_msg(
        {"jsonrpc": "2.0", "id": 11, "method": "_session/steering", "params": {"sessionId": "s1", "prompt": []}}
    )
    id1 = s1.to_agy[0]["id"]
    assert st.on_agy_msg({"jsonrpc": "2.0", "id": 10, "result": {"stopReason": "end_turn"}}).to_tern[0]["id"] == 11
    s2 = st.on_tern_msg(
        {"jsonrpc": "2.0", "id": 12, "method": "_session/steering", "params": {"sessionId": "s1", "prompt": []}}
    )
    id2 = s2.to_agy[0]["id"]
    assert st.on_agy_msg({"jsonrpc": "2.0", "id": id1, "result": {"stopReason": "end_turn"}}).to_tern[0]["id"] == 12
    assert st.on_agy_msg({"jsonrpc": "2.0", "id": id2, "result": {"stopReason": "end_turn"}}).to_tern[0]["id"] == 10

    # 3. Idle promptRequired
    st = ShimState()
    init(st)
    r = st.on_tern_msg(
        {
            "jsonrpc": "2.0",
            "id": 5,
            "method": "_session/steering",
            "params": {
                "sessionId": "s1",
                "prompt": [],
                "_meta": {"steering": {"idleBehavior": "promptRequired"}},
            },
        }
    )
    assert not r.to_agy
    assert r.to_tern[0]["result"] == {"outcome": "promptRequired", "reason": "noRunningTurn"}

    # 4. Error rollback
    st = ShimState()
    init(st)
    st.on_tern_msg(
        {"jsonrpc": "2.0", "id": 2, "method": "session/prompt", "params": {"sessionId": "s1", "prompt": []}}
    )
    s = st.on_tern_msg(
        {"jsonrpc": "2.0", "id": 3, "method": "_session/steering", "params": {"sessionId": "s1", "prompt": []}}
    )
    synth = s.to_agy[0]["id"]
    err = st.on_agy_msg({"jsonrpc": "2.0", "id": synth, "error": {"code": -32000, "message": "busy"}})
    assert err.to_tern[0]["id"] == 3 and "error" in err.to_tern[0]
    done = st.on_agy_msg({"jsonrpc": "2.0", "id": 2, "result": {"stopReason": "end_turn"}})
    assert done.to_tern[0]["id"] == 2

    # 5. Native steering passthrough
    st = ShimState()
    st.on_tern_msg({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {}})
    st.on_agy_msg(
        {"jsonrpc": "2.0", "id": 0, "result": {"protocolVersion": 1, "_meta": {"steering": {"supported": True}}}}
    )
    assert st.native_steering
    passthru = st.on_tern_msg(
        {"jsonrpc": "2.0", "id": 9, "method": "_session/steering", "params": {"sessionId": "s1", "prompt": []}}
    )
    assert passthru.to_agy[0]["method"] == "_session/steering" and not passthru.to_tern
    print("agy-acp-steer self-test: OK (5/5)")


def main() -> int:
    if len(sys.argv) == 2 and sys.argv[1] == "--self-test":
        _self_test()
        return 0
    if len(sys.argv) < 3:
        sys.stderr.write("usage: agy-acp-steer.py <real-agy> acp [args...]\n")
        return 2
    return _run_proxy(sys.argv[1], sys.argv[2:])


if __name__ == "__main__":
    raise SystemExit(main())
