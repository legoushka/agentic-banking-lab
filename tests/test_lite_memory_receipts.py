"""Only structured evidence can link two dialogs. No answer parsing or model required."""

from copy import deepcopy

import pytest

from services.lite.evidence import match_receipts

ROW = {
    "id": "abc",
    "source": "payment-center",
    "writer": "payment-requests-skill",
    "job": "42",
    "turn": "a",
    "layer": "episodic",
    "content": "Обзор счетов",
}
RECORD = {
    "agent_id": "skills.shared",
    "content": ROW["content"],
    "memory_type": ROW["layer"],
    "metadata": {
        "derived_from_job": "42",
        "turn_ref": "a",
        "origin_source": ROW["source"],
        "writer_agent": ROW["writer"],
    },
}
JOB = {
    "kind": "candidate",
    "agent_id": "skills.shared",
    "status": "completed",
    "conversation_id": "one",
    "source_metadata": {"source": ROW["source"], "writer_agent": ROW["writer"], "turn_ref": "a"},
}


def test_no_save_or_read_cannot_be_counted_from_a_reply():
    evidence = match_receipts([], {"travel": []}, {}, {}, "two", "b")
    assert evidence == {
        "new_ids_in_store": [],
        "write_set_matches": True,
        "created": [],
        "recalled": {"travel": []},
        "influence_on_answer": "not_measured",
    }


def test_missing_writer_receipt_is_not_an_empty_database():
    actual = match_receipts([], {}, {"abc": RECORD}, {}, "one", "a")
    assert actual["new_ids_in_store"] == ["abc"]
    assert not actual["write_set_matches"]


def test_exact_write_and_recall_are_separate_from_influence():
    docs, jobs = {"abc": RECORD}, {"42": JOB}
    write = match_receipts([ROW], {}, docs, jobs, "one", "a")
    assert write["created"][0] == {
        "id": "abc",
        "stored": True,
        "source_matches_job": True,
        "previous_dialog": False,
    }
    for conversation in ("one", "two"):
        read = match_receipts([], {"payments": [ROW]}, docs, jobs, conversation, "b")
        assert read["recalled"]["payments"][0]["previous_dialog"] is (conversation == "two")
        assert read["influence_on_answer"] == "not_measured"


@pytest.mark.parametrize("difference", ["no_doc", "no_job", "text", "writer", "origin", "pending"])
def test_unverified_links_do_not_count_as_previous_dialog(difference):
    docs, jobs = {"abc": deepcopy(RECORD)}, {"42": deepcopy(JOB)}
    if difference == "no_doc":
        docs = {}
    elif difference == "no_job":
        jobs = {}
    elif difference == "text":
        docs["abc"]["content"] = "Другой обзор"
    elif difference == "writer":
        jobs["42"]["source_metadata"]["writer_agent"] = "travel-skill"
    elif difference == "origin":
        jobs["42"]["source_metadata"]["source"] = "another-service"
    elif difference == "pending":
        jobs["42"]["status"] = "pending"
    receipt = match_receipts([], {"payments": [ROW]}, docs, jobs, "two", "b")
    item = receipt["recalled"]["payments"][0]
    assert not item["source_matches_job"]
    assert item["previous_dialog"] is None
