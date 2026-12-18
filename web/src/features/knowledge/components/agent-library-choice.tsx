import { useEffect, useState } from "react";
import {
	RadioGroup,
	RadioGroupItem,
} from "../../../components/ui/radio-group.tsx";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type {
	KnowledgeLibrary,
	KnowledgePairChoice,
} from "../../../lib/workspace/knowledge.ts";
import { failure } from "../../../utils/report.ts";
import { formatDate } from "../model/libraries.ts";
import { StateBadge } from "./knowledge-pane.tsx";

/** The pairing choice: a new empty Agent library, or one existing library of this account. */
export function AgentLibraryChoice({
	server,
	code,
	agent,
	choice,
	onChoice,
	disabled,
}: {
	server: WorkspaceClient;
	code: string;
	agent: string;
	choice: KnowledgePairChoice | undefined;
	onChoice: (choice: KnowledgePairChoice) => void;
	disabled: boolean;
}) {
	const [libraries, setLibraries] = useState<KnowledgeLibrary[]>();
	const [error, setError] = useState("");
	useEffect(() => {
		const request = new AbortController();
		void server
			.knowledge(
				"knowledge_pair_libraries",
				{ user_code: code },
				request.signal,
			)
			.then(
				(result) => {
					if (result.user_code !== code)
						throw new Error("Invalid library list.");
					setLibraries(result.libraries.filter((l) => l.kind === "agent"));
				},
				(e) => {
					if (!request.signal.aborted) setError(failure(e));
				},
			)
			.catch((e) => setError(failure(e)));
		return () => request.abort();
	}, [server, code]);
	const selectedId = choice?.type === "existing" ? choice.id : undefined;
	const selected = libraries?.find((library) => library.id === selectedId);
	const mode = choice?.type ?? "";
	return (
		<fieldset className="agent-library-choice" disabled={disabled}>
			<legend className="eyebrow">Agent library</legend>
			<p className="hint">
				Choose the library this agent reads and publishes to. Your Global
				library stays readable; the agent can only propose changes to it.
			</p>
			<RadioGroup
				value={mode}
				aria-label="Agent library"
				onValueChange={(value) => {
					if (value === "new") onChoice({ type: "new" });
					else {
						const first = libraries?.find((library) => !library.bound);
						const target = first ?? libraries?.[0];
						if (target)
							onChoice({
								type: "existing",
								id: target.id,
								replace: target.bound,
							});
					}
				}}
			>
				<RadioGroupItem value="new" className="agent-library-option">
					<strong>Create a new empty Agent library</strong>
					<small className="knowledge-note">
						Starts empty. Existing Agent libraries are kept.
					</small>
				</RadioGroupItem>
				<RadioGroupItem
					value="existing"
					className="agent-library-option"
					disabled={!libraries?.length}
				>
					<strong>Link an existing Agent library</strong>
					<small className="knowledge-note">
						{libraries && !libraries.length
							? "This account has no Agent library yet."
							: "The new agent takes over the library you choose."}
					</small>
				</RadioGroupItem>
			</RadioGroup>
			{error && (
				<p className="hint">Existing libraries could not be listed: {error}</p>
			)}
			{mode === "existing" && libraries && libraries.length > 0 && (
				<RadioGroup
					className="agent-library-table"
					value={selectedId ?? ""}
					aria-label="Existing Agent library"
					onValueChange={(id) => {
						const library = libraries.find((item) => item.id === id);
						if (library)
							onChoice({ type: "existing", id, replace: library.bound });
					}}
				>
					{libraries.map((library) => (
						<RadioGroupItem
							key={library.id}
							value={library.id}
							className="agent-library-row"
						>
							<bdi>{library.name}</bdi>
							<StateBadge tone={library.bound ? "success" : "neutral"}>
								{library.bound ? "Bound" : "Unbound"}
							</StateBadge>
							<small className="knowledge-note">
								{library.updated_at == null
									? "No changes yet"
									: `Last change ${formatDate(library.updated_at)}`}
							</small>
						</RadioGroupItem>
					))}
				</RadioGroup>
			)}
			{selected?.bound && (
				<p className="pairing-warning" role="alert">
					This library is bound to the current agent. If you continue, the
					binding moves to <bdi>{agent}</bdi> when it connects, and the current
					agent loses access to it. Cancel, expiry or a failed pairing changes
					nothing.
				</p>
			)}
		</fieldset>
	);
}
