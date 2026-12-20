"""Offline structured decisions for the same graph as the OpenAI-compatible client."""

import hashlib
import json
import re


class LocalEmbeddings:
    """Small deterministic bag of tokens, distinct from a semantic embedding model."""

    model = "lite-token-hash-256-v1"

    async def embed(self, text):
        result = [0.0] * 256
        for word in re.findall(r"\w+", text.casefold()) or [""]:
            result[hashlib.sha256(word.encode()).digest()[0]] += 1
        return result

    async def embed_many(self, texts):
        return [await self.embed(text) for text in texts]


def money(value):
    rubles = f"{value // 100:,}".replace(",", " ")
    return f"{rubles},{value % 100:02} ₽"


def route_rule(message):
    query = message.casefold()
    if any(w in query for w in ("новост", "портфел", "рынк", "инвест")):
        return "investments", "investments_keyword"
    if any(w in query for w in ("поездк", "путешеств", "перелёт", "авиабилет", "казан")):
        return "travel", "travel_keyword"
    if any(w in query for w in ("запрос", "оплат", "выставлен", "счета к")):
        return "payments", "payments_keyword"
    return "operations", "default"


def route(message):
    return route_rule(message)[0]


def summary(job):
    source = job["source_metadata"]["source"]
    data = json.loads(job["content"])
    if source == "payment-center":
        names = [b["counterparty"] for b in data["items"] if b["direction"] == "incoming"]
        return "В обзоре входящих запросов были " + ", ".join(names)
    if source == "internet":
        return (
            "В прошлом выпуске новостей — " + data["results"][0]["headline"]
            if data["results"]
            else None
        )
    if source == "travel-partner":
        return "Обсуждалось направление поездки — " + data["destination"]
    if source == "bank-portfolio":
        return "В обзоре портфеля фигурирует " + ", ".join(data["companies"])
    if source == "bank-operations":
        return "В истории встречались входящие переводы."
    return None


def answer(payload):
    data = payload["sources"]
    if "requests" in data:
        origins = {"payment-center"}
        status = {"paid": "оплачен", "pending": "ожидает", "simulated": "подтверждён в симуляторе"}
        lines = ["Запросы на оплату"]
        for bill in data["requests"]["items"]:
            kind = "Входящий" if bill["direction"] == "incoming" else "Выставленный"
            lines.append(
                f"{kind} {bill['id']} · {bill['counterparty']} · "
                f"{money(bill['amount_kopecks'])} · {status[bill['status']]}"
            )
    elif "internet" in data:
        origins = {"bank-portfolio", "internet"}
        lines = ["Учебная сводка"] + [
            row["company"] + " — " + row["headline"] for row in data["internet"]["results"]
        ]
    elif "travel" in data:
        origins = {"travel-partner"}
        travel = data["travel"]
        lines = [travel["destination"] + " · " + travel["summary"]]
        if "example_fare_rub" in travel:
            lines.append(f"Примерная цена перелёта {travel['example_fare_rub']} ₽.")
    elif "statement" in data:
        origins = {"bank-operations", "bank-statement"}
        accounts = data.get("accounts", {}).get("items", [])
        lines = ["Остаток " + money(accounts[0]["balance_kopecks"])] if accounts else []
        for row in data["statement"]["items"]:
            sign = "+" if row["direction"] == "incoming" else "−"
            lines.append(f"{row['date']} · {row['comment']} · {sign}{money(row['amount_kopecks'])}")
    else:
        origins = set()
        lines = ["Для обзора недостаточно доступных данных."]
    if not lines:
        lines = ["Источник не вернул записей."]
    for row in payload["memory_context"]:
        if row["metadata"]["origin_source"] in origins:
            lines.append("Ранее в памяти · " + row["content"])
            break
    return "\n".join(lines)


class FixedModel:
    async def generate_json(self, schema, *, operation, payload, instructions):
        if operation == "route_skill":
            return schema(intent=route(payload["message"]))
        if operation == "orchestrator_response":
            return schema(
                response="\n".join(x["response"] for x in payload["agent_results"].values())
            )
        if operation == "skill_answer":
            return schema(message=answer(payload)[:4000])
        if operation == "extract_statement_query":
            return schema()
        if operation == "extract_trip":
            city = "Казань" if "казан" in payload["message"].casefold() else None
            return schema(request_type="destination_info", destination=city)
        if operation == "migrate_working_memory":
            content = summary(payload)
            proposals = (
                []
                if not content
                else [
                    {
                        "content": content,
                        "rationale": "Сводка источника",
                        "memory_type": "semantic"
                        if payload["source_metadata"]["source"] == "internet"
                        else "episodic",
                    }
                ]
            )
            return schema(promotions=proposals, rationale="Учебные правила")
        raise ValueError(f"Unknown local decision: {operation}")
