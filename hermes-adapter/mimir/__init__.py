def register(ctx):
    from .adapter import RothcoldAgent, env_enablement, ready, standalone_send
    from .connect_command import connect_command
    from . import knowledge
    from .workspace_management import SCHEMA, TOOL, invoke

    ctx.register_command(
        "mimir-connect", handler=connect_command,
        description="Start pairing this local Hermes profile with Mimir",
    )

    ctx.register_tool(name=TOOL, toolset=TOOL, schema=SCHEMA, handler=invoke,
                      description="Manage the live Mimir workspace")

    # Hosted only, and only after the server enabled the knowledge base for this grant.
    ctx.register_tool(name=knowledge.TOOL, toolset=knowledge.TOOL, schema=knowledge.SCHEMA,
                      handler=knowledge.invoke, check_fn=knowledge.available,
                      description="Read the owner's Mimir knowledge base")

    ctx.register_platform(
        name="mimir", label="Mimir", adapter_factory=RothcoldAgent,
        check_fn=ready, validate_config=lambda config: ready(),
        # List both alternative credentials so the Gateway scrubs both from child environments.
        required_env=["ROTHCOLD_AGENT_ADAPTER_TOKEN", "ROTHCOLD_AGENT_INTEGRATION_TOKEN",
                      "ROTHCOLD_AGENT_ALLOWED_USERS"],
        env_enablement_fn=env_enablement,
        cron_deliver_env_var="ROTHCOLD_AGENT_HOME_CHANNEL",
        standalone_sender_fn=standalone_send,
        allowed_users_env="ROTHCOLD_AGENT_ALLOWED_USERS",
        display_tier="high",
        display_overrides={"streaming": False},
        max_message_length=65536,
        platform_hint=(
            "You are chatting via Mimir. Standard Markdown renders (headings, bold, italic, "
            "strikethrough, lists, blockquotes, tables, inline code, fenced code blocks, and http/https links). "
            "There is no native file or media attachment channel: state absolute file paths in text instead of MEDIA: tags."
        ),
    )
