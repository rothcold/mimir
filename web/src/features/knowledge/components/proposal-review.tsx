import { useCallback, useEffect, useState } from "react";
import { Button } from "../../../components/ui/button.tsx";
import { Card } from "../../../components/ui/card.tsx";
import { NoiseError } from "../../../lib/noise/noise-link.ts";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type {
	KnowledgeChange,
	KnowledgeHunk,
	KnowledgeLibrary,
	KnowledgeProposal,
} from "../../../lib/workspace/knowledge.ts";
import { failure } from "../../../utils/report.ts";
import { allPages } from "../api/knowledge-api.ts";
import { requestId, settleRequest } from "../model/draft-store.ts";
import { formatTime, originLabel, shortCommit } from "../model/libraries.ts";
import {
	Commit,
	DiffLines,
	KnowledgePane,
	LibraryBadge,
	type OpenView,
	Problem,
	StateBadge,
} from "./knowledge-pane.tsx";

const changeLabels: Record<KnowledgeChange["change"], string> = {
	added: "Added",
	modified: "Modified",
	deleted: "Deleted",
	renamed: "Renamed",
};

export function ProposalReview({
	server,
	id,
	libraries,
	open,
	changed,
}: {
	server: WorkspaceClient;
	id: string;
	libraries: KnowledgeLibrary[];
	open: OpenView;
	changed: () => void;
}) {
	const [proposal, setProposal] = useState<KnowledgeProposal>();
	const [moved, setMoved] = useState<string>();
	const [changes, setChanges] = useState<KnowledgeChange[]>();
	const [selected, setSelected] = useState<string>();
	const [hunks, setHunks] = useState<KnowledgeHunk[]>();
	const [error, setError] = useState("");
	const [busy, setBusy] = useState(false);
	const [done, setDone] = useState<string>();
	const load = useCallback(
		async (signal?: AbortSignal) => {
			try {
				const next = await server.knowledge(
					"knowledge_proposal",
					{ id },
					signal,
				);
				setProposal((old) => {
					if (old && old.current !== next.current) setMoved(old.current);
					return next;
				});
				setHunks(undefined);
				setSelected(undefined);
				// Review exactly what approval would publish: main to the merge result.
				const head = next.result;
				if (!head) return setChanges([]);
				const items = await allPages(
					async (after) =>
						(
							await server.knowledge(
								"knowledge_changes",
								{
									library: next.library,
									base: next.current,
									head,
									...(after && { after }),
								},
								signal,
							)
						).page,
				);
				setChanges(items);
				if (items[0]) setSelected(items[0].path);
			} catch (e) {
				if (!signal?.aborted) setError(failure(e));
			}
		},
		[server, id],
	);
	useEffect(() => {
		const request = new AbortController();
		void load(request.signal);
		return () => request.abort();
	}, [load]);
	useEffect(() => {
		if (!proposal?.result || !selected) return;
		const request = new AbortController();
		void server
			.knowledge(
				"knowledge_diff",
				{
					library: proposal.library,
					base: proposal.current,
					head: proposal.result,
					path: selected,
				},
				request.signal,
			)
			.then(
				(result) => setHunks(result.hunks),
				(e) => {
					if (!request.signal.aborted) setError(failure(e));
				},
			);
		return () => request.abort();
	}, [server, proposal, selected]);
	async function decide(decision: "approve" | "reject") {
		if (!proposal) return;
		// The decision binds the proposal and main commits shown on this page.
		const key = `decide:${proposal.id}:${proposal.proposal}:${proposal.current}:${decision}`;
		setBusy(true);
		setError("");
		try {
			const result = await server.knowledge("knowledge_decide_proposal", {
				request: requestId(key),
				id: proposal.id,
				proposal: proposal.proposal,
				current: proposal.current,
				decision,
			});
			settleRequest(key);
			changed();
			if (result.type === "knowledge_needs_resolution")
				return open({ name: "conflict", id: result.pending });
			setDone(
				result.type === "knowledge_saved"
					? `Approved. main @ ${shortCommit(result.commit)} now includes the proposal.`
					: decision === "approve"
						? "Approved."
						: "Rejected. main is unchanged.",
			);
		} catch (e) {
			if (e instanceof NoiseError && e.code !== "storage") settleRequest(key);
			if (e instanceof NoiseError && e.code === "conflict") {
				setError(
					"The proposal or main changed after you opened it. Review the new diff before you decide again.",
				);
				await load();
			} else setError(failure(e));
		} finally {
			setBusy(false);
		}
	}
	const library = libraries.find((item) => item.id === proposal?.library);
	// An empty global library has no main yet; every proposed file is then added.
	const mainLabel = (commit: string) =>
		commit ? `main @ ${shortCommit(commit)}` : "the empty library";
	const changedBaseline =
		Boolean(proposal?.baseline_changed) || moved !== undefined;
	return (
		<KnowledgePane
			trail={["Pending", "Proposal"]}
			title={
				proposal ? (
					<>
						Proposal from <bdi>{originLabel(proposal.origin)}</bdi>
					</>
				) : (
					"Proposal"
				)
			}
		>
			<Problem message={error} />
			{!proposal && !error && <p role="status">Loading proposal…</p>}
			{done && (
				<div className="knowledge-status" data-state="published" role="status">
					<p>{done}</p>
					<Button type="button" onClick={() => open({ name: "pending" })}>
						Back to pending
					</Button>
				</div>
			)}
			{proposal && !done && (
				<>
					{changedBaseline && (
						<p className="knowledge-status" data-state="warning" role="alert">
							Baseline changed.{" "}
							{moved !== undefined
								? `${mainLabel(moved)} changed to ${mainLabel(proposal.current)} after you opened this proposal.`
								: `main is now at ${shortCommit(proposal.current)}, not the commit the agent started from.`}{" "}
							Review the diff below, then decide again. An earlier view no
							longer counts.
						</p>
					)}
					<dl className="hermes-connection-facts knowledge-proposal-facts">
						<div>
							<dt>Initiator</dt>
							<dd>
								<bdi>{originLabel(proposal.origin)}</bdi>
							</dd>
						</div>
						<div>
							<dt>Target library</dt>
							<dd>
								<LibraryBadge library={library} />
							</dd>
						</div>
						<div>
							<dt>Proposal commit</dt>
							<dd>
								<Commit id={proposal.proposal} />
							</dd>
						</div>
						<div>
							<dt>Target baseline</dt>
							<dd>
								{proposal.current ? (
									<>
										main @ <Commit id={proposal.current} />
									</>
								) : (
									"No main yet (empty library)"
								)}
							</dd>
						</div>
						<div>
							<dt>Submitted</dt>
							<dd>{formatTime(proposal.created_at)}</dd>
						</div>
					</dl>
					{!proposal.result ? (
						<p className="knowledge-status" data-state="danger" role="alert">
							This proposal conflicts with {mainLabel(proposal.current)}, so
							there is no exact result to approve. You can reject it, or ask the
							agent to propose again from the current version.
						</p>
					) : (
						<div className="knowledge-review">
							<Card asChild>
								<section aria-label="Changed paths">
									<h2 className="knowledge-subhead">
										Changed paths{" "}
										<small className="knowledge-note">
											{changes?.length ?? ""}
										</small>
									</h2>
									<ul className="knowledge-changes">
										{changes?.map((change) => (
											<li key={change.path}>
												<button
													type="button"
													className="knowledge-tree-item quiet"
													aria-pressed={selected === change.path}
													onClick={() => setSelected(change.path)}
												>
													<StateBadge
														tone={
															change.change === "deleted"
																? "danger"
																: change.change === "added"
																	? "success"
																	: "neutral"
														}
													>
														{changeLabels[change.change]}
													</StateBadge>
													<code>
														{change.previous
															? `${change.previous} → ${change.path}`
															: change.path}
													</code>
												</button>
											</li>
										))}
									</ul>
								</section>
							</Card>
							<Card asChild>
								<section aria-label="Diff">
									{selected && (
										<p className="eyebrow">
											{selected} ·{" "}
											{proposal.current
												? `main ${shortCommit(proposal.current)}`
												: "empty library"}{" "}
											→ result {shortCommit(proposal.result)}
										</p>
									)}
									{hunks ? (
										<DiffLines lines={hunks.flatMap((hunk) => hunk.lines)} />
									) : (
										selected && <p role="status">Loading diff…</p>
									)}
								</section>
							</Card>
						</div>
					)}
					<div className="knowledge-import-foot">
						<p className="hint">
							{proposal.result
								? proposal.current
									? `Approving merges proposal ${shortCommit(proposal.proposal)} onto main @ ${shortCommit(proposal.current)}, exactly as shown. If either changes, you review again.`
									: `Approving creates main from proposal ${shortCommit(proposal.proposal)}, exactly as shown. If main is created first, you review again.`
								: "Rejecting leaves main unchanged."}
						</p>
						<div className="settings-actions">
							<Button
								variant="outline"
								type="button"
								disabled={busy}
								onClick={() => void decide("reject")}
							>
								Reject
							</Button>
							<Button
								type="button"
								disabled={busy || !proposal.result || changes === undefined}
								onClick={() => void decide("approve")}
							>
								{changedBaseline ? "Approve new diff" : "Approve"}
							</Button>
						</div>
					</div>
				</>
			)}
		</KnowledgePane>
	);
}
