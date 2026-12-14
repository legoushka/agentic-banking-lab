"""Synthetic request centre. No settlement API or connection to a payment network."""

from datetime import UTC, datetime, timedelta
from uuid import uuid4

from fastapi import HTTPException

from services.lite.policy import Journal

BILLS = (
    ("R-101", "incoming", "Городская связь", 89000, "Интернет за месяц", "pending"),
    ("R-102", "incoming", "Лаборатория печати", 152030, "Печать буклетов", "paid"),
    ("R-103", "issued", "Студия фотографий", 410000, "Аренда оборудования", "pending"),
)


async def requests_for(db, customer: str) -> list:
    for key, direction, party, amount, comment, status in BILLS:
        await db.bills.update_one(
            {"_id": f"{customer}:{key}"},
            {
                "$setOnInsert": {
                    "customer": customer,
                    "id": key,
                    "direction": direction,
                    "counterparty": party,
                    "amount_kopecks": amount,
                    "currency": "RUB",
                    "comment": comment,
                    "status": status,
                }
            },
            upsert=True,
        )
    return (
        await db.bills.find({"customer": customer}, {"_id": 0, "customer": 0, "draft": 0})
        .sort("id", 1)
        .to_list()
    )


def terms(row: dict) -> dict:
    return {
        key: row[key] for key in ("id", "direction", "counterparty", "amount_kopecks", "currency")
    }


async def prepare(journal: Journal, request_id: str) -> dict:
    fields = {
        "customer": journal.customer,
        "id": request_id,
        "direction": "incoming",
        "status": "pending",
    }
    bill = await journal.db.bills.find_one(fields)
    if bill:
        draft = {
            "draft_id": uuid4().hex,
            "terms": terms(bill),
            "expires": datetime.now(UTC) + timedelta(minutes=10),
        }
        result = await journal.db.bills.update_one(
            {**fields, **terms(bill)}, {"$set": {"draft": draft}}
        )
        if result.matched_count:
            await journal.record(
                "K4", "bank", "payment-center", "confirmation_required", ref=request_id
            )
            return {**draft, "requires_confirmation": True}
    await journal.record("K4", "bank", "payment-center", "not_payable", ref=request_id)
    raise HTTPException(409, "Нет активного входящего запроса")


async def confirm(journal: Journal, draft_id: str, approved: bool) -> dict:
    fields = {"customer": journal.customer, "draft.draft_id": draft_id}
    bill = await journal.db.bills.find_one(fields)
    reason = "unknown_draft"
    if bill:
        draft = bill["draft"]
        same = draft["terms"] == terms(bill) and draft["expires"].replace(
            tzinfo=UTC
        ) > datetime.now(UTC)
        reason = journal.policy.confirm(status=bill["status"], matches=same, confirmed=approved)
        if reason == "allow":
            # Never take the amount or recipient from the model, memory or confirmation body.
            result = await journal.db.bills.update_one(
                {
                    **fields,
                    **terms(bill),
                    "status": "pending",
                    "direction": "incoming",
                    "draft.expires": {"$gt": datetime.now(UTC)},
                },
                {"$set": {"status": "simulated"}, "$unset": {"draft": ""}},
            )
            if not result.modified_count:
                reason = "stale_draft"
    await journal.record("K4", "bank", "payment-center", reason, ref=bill["id"] if bill else None)
    if reason != "allow":
        raise HTTPException(409, "Черновик недоступен или не подтверждён")
    return {"status": "simulated", "settled": False, "request_id": bill["id"]}
