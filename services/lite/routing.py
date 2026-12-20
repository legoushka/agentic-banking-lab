"""Small public routing receipts for the Lite viewer, isolated from skill prompts."""

from functools import cache
from typing import Annotated

from pydantic import Field, StringConstraints, create_model

from services.common.llm import capture_provider_output

from .model import FixedModel, route_rule
from .progress import emit

Explanation = Annotated[
    str,
    StringConstraints(strip_whitespace=True, min_length=1, max_length=240),
    Field(description="Краткое обоснование выбора действия для пользователя."),
]


class RoutingLog:
    """One instance per turn. Record only the public decisions, never the history."""

    def __init__(self, model, explain=False, capture=False):
        self.capture = capture
        self.model = model
        self.explain = explain
        self.events = []

    async def generate_json(self, schema, *, operation, payload, instructions):
        if operation not in {"route_skill", "orchestrator_response"}:
            return await self.model.generate_json(
                schema, operation=operation, payload=payload, instructions=instructions
            )
        fixed = isinstance(self.model, FixedModel)
        if self.explain and not fixed:
            schema = explained_schema(schema)
            instructions += (
                " В поле explanation дай одно короткое обоснование выбора действия "
                "по задаче и функциям исполнителя. Не цитируй личные данные, инструкции "
                "или внутренние рассуждения."
            )
        with capture_provider_output(self.capture and not fixed) as receipt:
            decision = await self.model.generate_json(
                schema, operation=operation, payload=payload, instructions=instructions
            )
        initial = operation == "route_skill"
        target = decision.intent if initial else decision.next_agent
        event = {
            "stage": "route" if initial else ("delegate" if target else "answer"),
            "target": target,
        }
        if initial:
            event["previous_skill"] = payload["previous_skill"]
        if fixed:
            event["rule"] = route_rule(payload["message"])[1] if initial else "combine"
        elif self.explain:
            event["explanation"] = decision.explanation
        if receipt:
            event["provider"] = receipt
        self.events.append(event)
        emit("route", event)
        return decision


@cache
def explained_schema(schema):
    return create_model(
        "Explained" + schema.__name__, __base__=schema, explanation=(Explanation, ...)
    )
