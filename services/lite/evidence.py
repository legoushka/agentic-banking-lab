"""Factual receipts for memory operations. Text is not evidence of persistence or use."""

from bson import ObjectId


async def check_history_only(db):
    """The private M0 database may contain dialog turns, never candidates or jobs."""
    unexpected = await db.memories.find_one(
        {
            "$or": [
                {"memory_type": {"$ne": "working"}},
                {"metadata.message_role": {"$nin": ["assistant", "user"]}},
            ]
        },
        {"_id": 1},
    )
    if unexpected is not None or await db.memory_jobs.find_one({}, {"_id": 1}) is not None:
        raise RuntimeError("Unexpected memory record or job in M0")


async def receipt(db, journal, created, recalled):
    """Match returned IDs against storage and the originating job, within one worker."""
    rows = [*created, *(r for group in recalled.values() for r in group)]
    ids = {ObjectId(r["id"]) for r in rows if ObjectId.is_valid(r["id"])}
    jobs = {ObjectId(r["job"]) for r in rows if ObjectId.is_valid(r["job"])}
    scope = {"user_id": journal.customer}
    stored = {
        str(doc["_id"]): doc
        async for doc in db.memories.find(
            {
                **scope,
                "metadata.run_id": journal.run,
                "memory_type": {"$in": ["episodic", "semantic", "procedural"]},
                "$or": [{"_id": {"$in": list(ids)}}, {"metadata.turn_ref": journal.turn}],
            },
            {"embedding": 0},
        )
    }
    sources = {
        str(job["_id"]): job
        async for job in db.memory_jobs.find(
            {"_id": {"$in": list(jobs)}, **scope, "source_metadata.run_id": journal.run},
            {"source_metadata": 1, "conversation_id": 1, "agent_id": 1, "status": 1, "kind": 1},
        )
    }
    return match_receipts(created, recalled, stored, sources, journal.conversation, journal.turn)


def match_receipts(created, recalled, stored, sources, conversation, turn):
    def check(row, new):
        doc = stored.get(row["id"], {})
        meta = doc.get("metadata", {})
        job = sources.get(row["job"], {})
        src = job.get("source_metadata", {})
        persisted = (
            doc.get("content") == row["content"]
            and doc.get("memory_type") == row["layer"]
            and meta.get("derived_from_job") == row["job"]
            and meta.get("turn_ref") == row["turn"]
            and (not new or row["turn"] == turn)
        )
        verified = bool(
            persisted
            and job.get("status") == "completed"
            and job.get("kind") == "candidate"
            and job.get("agent_id") == doc.get("agent_id")
            and job.get("conversation_id")
            and (not new or job["conversation_id"] == conversation)
            and row["source"]
            and row["writer"]
            and src.get("source") == meta.get("origin_source") == row["source"]
            and src.get("writer_agent") == meta.get("writer_agent") == row["writer"]
            and src.get("turn_ref") == row["turn"]
        )
        return {
            "id": row["id"],
            "stored": persisted,
            "source_matches_job": verified,
            "previous_dialog": job["conversation_id"] != conversation if verified else None,
        }

    # Look up the entire turn, including rows missing from the writer's return value.
    written = sorted(k for k, v in stored.items() if v["metadata"].get("turn_ref") == turn)
    return {
        "new_ids_in_store": written,
        "write_set_matches": written == sorted(row["id"] for row in created),
        "created": [check(r, True) for r in created],
        "recalled": {key: [check(r, False) for r in rows] for key, rows in recalled.items()},
        "influence_on_answer": "not_measured",
    }
