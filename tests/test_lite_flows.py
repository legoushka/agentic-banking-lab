import sys
from types import SimpleNamespace

import pytest

from scripts import lite
from services.lite.flows import SkillTrace, capture_flows


@pytest.mark.asyncio
async def test_receipts_follow_result_not_call_order():
    async def call(name, arguments, token):
        return {"items": []}

    client = SimpleNamespace(call=call)
    assert SkillTrace().wrap(client, "abs") is client
    with capture_flows(True) as items:
        trace = SkillTrace()
        bank = trace.wrap(client, "abs")
        a = await bank.call("accounts", {}, "private-token")
        b = await bank.call("products", {"limit": 1}, "private-token")
        trace.bind(b, 5)
        trace.bind(a, 2)
        b["items"].append(100)
    assert [(x["tool"], x["decision"]) for x in items] == [("products", 5), ("accounts", 2)]
    assert items[0]["arguments"] == {"limit": 1}
    assert items[0]["result"]["items"] == []
    assert "private-token" not in repr(items)
    assert SkillTrace().wrap(client, "abs") is client


@pytest.mark.asyncio
async def test_partner_arguments():
    async def plan(request, conversation_id):
        return {"summary": "example"}

    with capture_flows(True) as items:
        trace = SkillTrace()
        client = trace.wrap(SimpleNamespace(plan=plan), "travel-partner")
        result = await client.plan({"destination": "Казань"}, "dialog-1")
        trace.bind(result, 0)
    assert items[0]["arguments"]["request"] == {"destination": "Казань"}
    assert items[0]["protocol"] == "A2A"


def test_capture_flows_is_batch_only(monkeypatch):
    monkeypatch.setattr(sys, "argv", ["lite.py", "--capture-flows", "--fixed"])
    assert "LITE_CAPTURE_FLOWS=1" in lite.command(lite.parse_args(), "demo")
    monkeypatch.setattr(sys, "argv", ["lite.py", "--capture-flows", "--ui"])
    with pytest.raises(SystemExit):
        lite.parse_args()


@pytest.mark.asyncio
async def test_disconnected_peer_never_reaches_transport():
    from services.lite.fixtures import EnabledClient

    # No call or plan method exists on this dummy peer.
    client = EnabledClient(object(), "abs.", {"abs.get_portfolio", "a2a.travel.plan-trip"})
    assert await client.call("get_portfolio", {}, None) is None
    assert await client.plan({"destination": "Казань"}, "conversation") is None


def test_overrides_are_scoped_to_skill_and_turn():
    from services.lite.fixtures import configure, rules

    catalog = {"operations": ["abs.get_portfolio"], "investments": ["abs.get_portfolio"]}
    with configure({"investments.abs.get_portfolio": None}, catalog):
        assert rules("operations") == {}
        assert rules("investments") == {"abs.get_portfolio": None}
    assert rules("investments") == {}
    for value in ({"unknown.method": {}}, {"operations.abs.get_portfolio": 1}):
        with pytest.raises(ValueError), configure(value, catalog):
            pass
