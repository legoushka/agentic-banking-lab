from __future__ import annotations

import json
import logging
import os
from contextlib import contextmanager
from contextvars import ContextVar
from typing import Any, TypeVar
from urllib.parse import urlsplit

import httpx
from fastapi import FastAPI, Request
from fastapi.responses import JSONResponse
from openai import (
    APIConnectionError,
    APIStatusError,
    APITimeoutError,
    AsyncOpenAI,
    AuthenticationError,
    OpenAIError,
    RateLimitError,
)
from pydantic import BaseModel, ValidationError

from services.common.tracing import observation, traced

logger = logging.getLogger(__name__)
SchemaT = TypeVar("SchemaT", bound=BaseModel)


# Bound to a single awaited call. This is deliberately separate from telemetry,
# parsed model outputs, prompts, and the next request on a shared client.
_capture: ContextVar[tuple[bool, dict] | None] = ContextVar("provider_output", default=None)
_calls: ContextVar[list | None] = ContextVar("batch_prompts", default=None)


_reasoning = ContextVar("batch_reasoning", default=False)
_actor = ContextVar("batch_actor", default="")


@contextmanager
def call_actor(identity: str):
    token = _actor.set(identity)
    try:
        yield
    finally:
        _actor.reset(token)


@contextmanager
def capture_prompts(enabled: bool, *, reasoning=False):
    """Private, per-turn export of validated calls in completion order."""
    calls = []
    token = _calls.set(calls if enabled else None)
    reason_token = _reasoning.set(reasoning)
    try:
        yield calls
    finally:
        _calls.reset(token)
        _reasoning.reset(reason_token)


@contextmanager
def capture_provider_output(enabled: bool):
    receipt = {}
    token = _capture.set((enabled, receipt))
    try:
        yield receipt
    finally:
        _capture.reset(token)


def _provider_output(message, usage, model, attempt):
    text = getattr(message, "reasoning_content", None)
    details = getattr(usage, "completion_tokens_details", None)
    tokens = getattr(details, "reasoning_tokens", None)
    receipt = {"model": model, "attempt": attempt}
    if isinstance(text, str) and text.strip():
        receipt["reasoning_content"] = text
    if isinstance(tokens, int) and tokens >= 0:
        receipt["reasoning_tokens"] = tokens
    return receipt


class LLMServiceError(RuntimeError):
    """User-safe error raised when an LLM-backed agent cannot complete a step."""

    def __init__(
        self,
        message: str,
        *,
        code: str = "llm_unavailable",
        status_code: int = 503,
    ) -> None:
        super().__init__(message)
        self.code = code
        self.status_code = status_code


class LLMResponseError(LLMServiceError):
    def __init__(self, message: str = "ИИ-модель вернула некорректный структурированный ответ"):
        super().__init__(message, code="llm_invalid_response", status_code=502)


class LLMClient:
    """Required OpenAI-compatible LLM client used by every agent in the stand."""

    def __init__(self, component: str) -> None:
        self.component = component
        self.api_key = os.getenv("OPENAI_API_KEY", "").strip()
        self.base_url = os.getenv("OPENAI_BASE_URL", "https://api.openai.com/v1").strip()
        self.model = os.getenv("OPENAI_MODEL", "gpt-5-mini").strip()
        self.json_mode = os.getenv("OPENAI_JSON_MODE", "true").lower() == "true"
        try:
            timeout = float(os.getenv("OPENAI_TIMEOUT_SECONDS", "45"))
        except ValueError:
            timeout = 45.0
        self.client = AsyncOpenAI(
            api_key=self.api_key or "not-configured",
            base_url=self.base_url or "https://api.openai.com/v1",
            timeout=timeout,
            max_retries=0,
        )

    @property
    def configured(self) -> bool:
        return bool(self.api_key and self.base_url and self.model)

    def public_config(self) -> dict[str, Any]:
        parsed = urlsplit(self.base_url)
        provider = parsed.netloc or parsed.path or "not-configured"
        return {
            "required": True,
            "configured": self.configured,
            "model": self.model or "not-configured",
            "provider": provider,
        }

    @traced("llm.generate-json", as_type="chain")
    async def generate_json(
        self,
        schema: type[SchemaT],
        *,
        instructions: str,
        payload: Any,
        operation: str,
    ) -> SchemaT:
        if not self.configured:
            raise LLMServiceError(
                "ИИ-модель недоступна: задайте OPENAI_API_KEY, OPENAI_BASE_URL и OPENAI_MODEL"
            )

        schema_json = json.dumps(schema.model_json_schema(), ensure_ascii=False)
        system_message = (
            f"{instructions}\n\n"
            "Верни только один JSON-объект без Markdown. "
            f"Он обязан соответствовать JSON Schema: {schema_json}"
        )
        request: dict[str, Any] = {
            "model": self.model,
            "messages": [
                {"role": "system", "content": system_message},
                {
                    "role": "user",
                    "content": json.dumps(payload, ensure_ascii=False, default=str),
                },
            ],
        }
        if self.json_mode:
            request["response_format"] = {"type": "json_object"}

        context_metadata = {}
        if isinstance(payload, dict) and "conversation_history" in payload:
            memories = payload.get("memory_context", [])
            context_metadata = {
                "current_date": payload.get("current_date"),
                "timezone": payload.get("timezone"),
                "has_customer_profile": bool(payload.get("customer_profile")),
                "conversation_messages": len(payload["conversation_history"]),
                "memory_records": len(memories),
                "memory_layers": {
                    layer: sum(item.get("memory_type") == layer for item in memories)
                    for layer in ("episodic", "semantic", "procedural")
                },
            }

        for format_attempt in range(2):
            with observation(
                f"llm.{self.component}.{operation}",
                as_type="generation",
                input=request["messages"],
                model=self.model,
                model_parameters={
                    key: value for key, value in request.items() if key not in {"messages", "model"}
                },
                metadata={
                    "component": self.component,
                    "schema": schema.__name__,
                    "format_attempt": format_attempt + 1,
                    **context_metadata,
                },
            ) as span:
                try:
                    response = await self.client.chat.completions.create(**request)
                except (APIConnectionError, APITimeoutError) as exc:
                    logger.warning("LLM connection failed for %s: %s", self.component, exc)
                    raise LLMServiceError(
                        "ИИ-модель недоступна: не удалось подключиться к провайдеру"
                    ) from exc
                except AuthenticationError as exc:
                    logger.warning("LLM authentication failed for %s", self.component)
                    raise LLMServiceError(
                        "ИИ-модель недоступна: провайдер отклонил API-ключ"
                    ) from exc
                except RateLimitError as exc:
                    logger.warning("LLM rate limit for %s", self.component)
                    raise LLMServiceError(
                        "ИИ-модель временно недоступна: превышен лимит провайдера"
                    ) from exc
                except APIStatusError as exc:
                    logger.warning(
                        "LLM provider returned HTTP %s for %s", exc.status_code, self.component
                    )
                    raise LLMServiceError(
                        f"ИИ-модель недоступна: провайдер вернул HTTP {exc.status_code}"
                    ) from exc
                except OpenAIError as exc:
                    logger.warning(
                        "OpenAI SDK error for %s: %s", self.component, type(exc).__name__
                    )
                    raise LLMServiceError("ИИ-модель недоступна: ошибка провайдера") from exc

                if not response.choices or not response.choices[0].message.content:
                    raise LLMResponseError("ИИ-модель не вернула ответ")
                raw_content = response.choices[0].message.content
                usage = getattr(response, "usage", None)
                usage_details = {
                    key: value
                    for key, value in {
                        "input": getattr(usage, "prompt_tokens", None),
                        "output": getattr(usage, "completion_tokens", None),
                    }.items()
                    if value is not None
                }
                span.update(
                    output={"role": "assistant", "content": raw_content},
                    usage_details=usage_details or None,
                )
                content = raw_content.strip()
                if content.startswith("```"):
                    lines = content.splitlines()
                    content = "\n".join(lines[1:-1]).strip()
                try:
                    parsed = schema.model_validate_json(content)
                except (ValidationError, ValueError, json.JSONDecodeError) as exc:
                    validation_summary = _validation_error_summary(exc)
                    span.update(level="WARNING", status_message=validation_summary)
                    logger.warning(
                        "Invalid LLM JSON for %s/%s (attempt %s): %s",
                        self.component,
                        operation,
                        format_attempt + 1,
                        validation_summary,
                    )
                    if format_attempt == 0:
                        request["messages"] = [
                            *request["messages"],
                            {"role": "assistant", "content": raw_content[:12000]},
                            {
                                "role": "user",
                                "content": (
                                    "Предыдущий ответ не прошёл JSON Schema validation. "
                                    f"Ошибки: {validation_summary}. Исправь ответ и верни "
                                    "только валидный JSON-объект."
                                ),
                            },
                        ]
                        continue
                    raise LLMResponseError() from exc
                capture = _capture.get()
                calls = _calls.get()
                if calls is not None:
                    call_id = len(calls)
                    calls.append(
                        {
                            "id": call_id,
                            "operation": operation,
                            "component": self.component,
                            "model": self.model,
                            "attempt": format_attempt + 1,
                            "messages": request["messages"],
                            "actor": _actor.get(),
                            "response": json.loads(content),
                            **(
                                _provider_output(
                                    response.choices[0].message,
                                    usage,
                                    self.model,
                                    format_attempt + 1,
                                )
                                if _reasoning.get()
                                else {}
                            ),
                        }
                    )
                    if capture is not None:
                        capture[1]["call_id"] = call_id
                if capture is not None and capture[0]:
                    capture[1].update(
                        _provider_output(
                            response.choices[0].message, usage, self.model, format_attempt + 1
                        )
                    )
                return parsed

        raise LLMResponseError()


def install_llm_error_handlers(app: FastAPI) -> None:
    @app.exception_handler(LLMServiceError)
    async def llm_error_handler(_: Request, exc: LLMServiceError) -> JSONResponse:
        return JSONResponse(
            status_code=exc.status_code,
            content={"detail": str(exc), "code": exc.code},
        )


def raise_upstream_llm_error(response: httpx.Response) -> None:
    """Preserve a user-safe LLM error across internal HTTP/A2A boundaries."""
    if response.status_code not in {502, 503}:
        return
    try:
        body = response.json()
    except ValueError:
        return
    code = body.get("code")
    if code not in {"llm_unavailable", "llm_invalid_response"}:
        return
    raise LLMServiceError(
        str(body.get("detail") or "ИИ-модель недоступна"),
        code=str(code),
        status_code=response.status_code,
    )


def _validation_error_summary(exc: Exception) -> str:
    """Describe schema failures without echoing model output or prompt data."""
    if isinstance(exc, ValidationError):
        issues = [
            {
                "location": ".".join(str(part) for part in issue.get("loc", ())),
                "type": issue.get("type"),
                "message": issue.get("msg"),
            }
            for issue in exc.errors(include_input=False, include_url=False)[:5]
        ]
        return json.dumps(issues, ensure_ascii=False)
    return type(exc).__name__
