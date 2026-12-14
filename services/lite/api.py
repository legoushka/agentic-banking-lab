from contextlib import asynccontextmanager
from pathlib import Path

from fastapi import Depends, FastAPI, HTTPException, Request
from fastapi.responses import FileResponse
from pydantic import BaseModel, ConfigDict, Field, StrictBool

from services.common.auth import require_principal
from services.common.llm import install_llm_error_handlers

from .payments import confirm, prepare
from .runtime import worker


class Dialog(BaseModel):
    model_config = ConfigDict(extra="forbid", str_strip_whitespace=True)
    conversation_id: str = Field(min_length=3, max_length=128)


class Message(Dialog):
    message: str = Field(min_length=1, max_length=4000)


class Draft(Dialog):
    request_id: str = Field(min_length=1, max_length=32)


class Confirmation(Dialog):
    draft_id: str = Field(pattern="^[a-f0-9]{32}$")
    approved: StrictBool


async def customer(request: Request):
    if request.app.state.info["authentication"] == "demo":
        return "customer-001"
    principal = await require_principal(
        authorization=request.headers.get("authorization"), x_debug_user=None
    )
    if not principal.customer_id:
        raise HTTPException(403, "Требуется идентификатор клиента")
    return principal.customer_id


@asynccontextmanager
async def lifespan(app):
    async with worker() as (assistant, info):
        app.state.assistant = assistant
        app.state.info = info
        yield


def create_app():
    app = FastAPI(title="Банковский ассистент · Lite", lifespan=lifespan)
    install_llm_error_handlers(app)

    @app.get("/", include_in_schema=False)
    async def index():
        return FileResponse(Path(__file__).with_name("index.html"))

    @app.get("/health")
    async def health():
        await app.state.assistant.db.command("ping")
        return {"status": "ok", **app.state.info}

    @app.post("/v1/chat")
    async def chat(body: Message, user=Depends(customer)):
        return await app.state.assistant.chat(user, body.conversation_id, body.message)

    @app.get("/v1/decisions")
    async def decisions(user=Depends(customer)):
        db = app.state.assistant.db
        return (
            await db.decisions.find({"customer": user}, {"_id": 0, "customer": 0})
            .sort("_id", -1)
            .limit(100)
            .to_list()
        )

    @app.post("/v1/drafts")
    async def draft(body: Draft, user=Depends(customer)):
        journal = app.state.assistant.journal(user, body.conversation_id)
        return {**await prepare(journal, body.request_id), "decisions": journal.events}

    @app.post("/v1/confirm")
    async def confirmation(body: Confirmation, user=Depends(customer)):
        journal = app.state.assistant.journal(user, body.conversation_id)
        return {**await confirm(journal, body.draft_id, body.approved), "decisions": journal.events}

    return app
