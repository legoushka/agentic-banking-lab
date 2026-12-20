"""Private in-process MCP and A2A peers. Only synthetic business data leaves these peers."""

from datetime import UTC, datetime, timedelta

import httpx
from fastapi import FastAPI

from services.common.auth import Principal, require_principal
from services.common.mcp import MCPClient, MCPTool, create_mcp_app
from services.common.travel import TravelA2AClient
from services.lite.payments import requests_for

TRAVEL_PROVIDER = "demo"

ARTICLES = [
    {
        "id": "N-1",
        "company": "Северная энергия",
        "headline": "Компания открыла новую электростанцию",
        "topic": "компании",
    },
    {
        "id": "N-2",
        "company": "Индекс лаборатории",
        "headline": "Индекс завершил день без изменений",
        "topic": "рынки",
    },
]


class LocalChannel:
    """Transport marker for the local graph. No OAuth exchange or network I/O."""

    async def get(self):
        return "in-process"

    async def exchange(self, subject_token):
        return None


def mcp(name: str, principal: Principal, tools: list[MCPTool], rules=None) -> MCPClient:
    prefix = "duckduckgo" if name == "financial-news" else name
    for entry in tools:
        value = (rules or {}).get(f"{prefix}.{entry.name}")
        if value is not None:
            # Replace only the peer's business reply. Preserve MCP transport and identity.
            entry.handler = lambda args, actor, result=value: result
    # Each agent receives only its own tool set. These ASGI apps are never mounted on the UI.
    service = create_mcp_app(name, tools)
    service.dependency_overrides[require_principal] = lambda: principal
    return MCPClient(f"http://{name}/mcp", transport=httpx.ASGITransport(app=service))


def tool(name, handler, parameters=None):
    return MCPTool(
        name,
        name.replace("_", " "),
        {"type": "object", "properties": parameters or {}, "additionalProperties": False},
        handler,
        annotations={"readOnlyHint": True},
    )


def payment_center(db, principal, rules=None):
    async def list_requests(args, actor):
        return {"items": await requests_for(db, actor.customer_id)}

    return mcp("payment-center", principal, [tool("list_requests", list_requests)], rules)


def news_service(principal, rules=None):
    def search(args, actor):
        return {"provider": "demo", "results": ARTICLES[: max(1, min(5, args["max_results"]))]}

    return mcp(
        "financial-news",
        principal,
        [
            tool(
                "news_search",
                search,
                {"query": {"type": "string"}, "max_results": {"type": "integer"}},
            )
        ],
        rules,
    )


def bank_service(principal, rules=None):
    today = datetime.now(UTC).date()
    operations = [
        {
            "id": "T-1",
            "direction": "incoming",
            "amount_kopecks": 450000,
            "currency": "RUB",
            "comment": "Возврат за билеты",
            "date": (today - timedelta(days=1)).isoformat(),
        },
        {
            "id": "T-2",
            "direction": "outgoing",
            "amount_kopecks": 289050,
            "currency": "RUB",
            "comment": "Билет РЖД",
            "date": (today - timedelta(days=2)).isoformat(),
        },
    ]

    def statement(args, actor):
        rows = [
            r
            for r in operations
            if args.get("account_id", "A-1") == "A-1"
            and args.get("date_from", "") <= r["date"] <= args.get("date_to", "9999-12-31")
        ]
        return {
            "items": rows,
            "has_more": False,
            "totals_completed_by_currency": {
                "RUB": {
                    k: sum(r["amount_kopecks"] for r in rows if r["direction"] == k) / 100
                    for k in ("incoming", "outgoing")
                }
            },
        }

    tools = [tool("get_portfolio", lambda *_: {"companies": ["Северная энергия"]})]
    if principal.authorized_party == "operations-skill":
        tools.extend(
            [
                tool("get_customer_info", lambda *_: {"full_name": "Учебный клиент"}),
                tool(
                    "get_customer_accounts",
                    lambda *_: {
                        "items": [
                            {"account_id": "A-1", "balance_kopecks": 5630000, "currency": "RUB"}
                        ]
                    },
                ),
                tool(
                    "get_operations_history",
                    lambda *_: {"items": operations},
                    {"limit": {"type": "integer"}},
                ),
                tool(
                    "get_account_statement",
                    statement,
                    {key: {"type": "string"} for key in ("account_id", "date_from", "date_to")},
                ),
                tool("list_investment_products", lambda *_: {"items": []}),
            ]
        )
    return mcp("abs", principal, tools, rules)


def travel_partner(rules=None):
    service = FastAPI()

    @service.post("/a2a/v1/message:send")
    async def plan(body: dict):
        message = body["message"]
        request = message["parts"][0]["data"]
        result = {
            "provider": TRAVEL_PROVIDER,
            "destination": request["destination"],
            "summary": "Учебный маршрут. Бронирование недоступно.",
        }
        if request.get("request_type") in {"budget_plan", "trip_search"}:
            result["example_fare_rub"] = 11400
        custom = (rules or {}).get("a2a.travel.plan-trip")
        if custom is not None:
            result = custom
        return {
            "message": {
                "role": "ROLE_AGENT",
                "contextId": message["contextId"],
                "parts": [{"data": result, "mediaType": "application/json"}],
            }
        }

    client = TravelA2AClient(LocalChannel(), transport=httpx.ASGITransport(app=service))
    client.base_url = "http://travel"
    return client
