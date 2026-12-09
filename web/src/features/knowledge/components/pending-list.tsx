import { Button } from "../../../components/ui/button.tsx";
import { Card } from "../../../components/ui/card.tsx";
import type {
	KnowledgeLibrary,
	KnowledgePendingItem,
} from "../../../lib/workspace/knowledge.ts";
import { formatTime, originLabel } from "../model/libraries.ts";
import {
	KnowledgePane,
	LibraryBadge,
	type OpenView,
	Problem,
	StateBadge,
} from "./knowledge-pane.tsx";

function PendingRow({
	item,
	library,
	open,
}: {
	item: KnowledgePendingItem;
	library: KnowledgeLibrary | undefined;
	open: OpenView;
}) {
	const proposal = item.kind === "proposal";
	const action = proposal
		? item.state === "baseline_changed"
			? "Review new diff"
			: "Review"
		: item.state === "draft"
			? "Continue"
			: "Resolve";
	const paths = `${item.paths} ${item.paths === 1 ? "path" : "paths"}`;
	return (
		<li className="knowledge-pending-row">
			<div>
				<p className="knowledge-title-row">
					<strong>
						{proposal ? "Proposal" : "Conflict"} from{" "}
						<bdi>{originLabel(item.origin)}</bdi>
					</strong>
					<LibraryBadge library={library} />
					{item.state === "baseline_changed" && (
						<StateBadge tone="warning">Baseline changed</StateBadge>
					)}
					{item.state === "draft" && (
						<StateBadge tone="neutral">Draft saved</StateBadge>
					)}
				</p>
				<small className="knowledge-note">
					{proposal ? "Proposed" : "Staged"} by {originLabel(item.origin)} ·{" "}
					{paths} · {formatTime(item.created_at)}
				</small>
			</div>
			<Button
				variant={item.state === "draft" ? "outline" : "default"}
				type="button"
				onClick={() =>
					open(
						proposal
							? { name: "proposal", id: item.id }
							: { name: "conflict", id: item.id },
					)
				}
			>
				{action}
			</Button>
		</li>
	);
}

export function PendingList({
	pending,
	libraries,
	error,
	open,
}: {
	pending: KnowledgePendingItem[] | undefined;
	libraries: KnowledgeLibrary[];
	error: string;
	open: OpenView;
}) {
	const groups = [
		{
			title: "Proposals",
			items: pending?.filter((item) => item.kind === "proposal") ?? [],
		},
		{
			title: "Conflicts",
			items: pending?.filter((item) => item.kind === "conflict") ?? [],
		},
	];
	return (
		<KnowledgePane trail={["Pending"]} title="Pending">
			<p className="hint">
				Proposals wait for your decision, even after the conversation ends.
				Conflicts keep the change safe until you resolve it. Nothing here
				changes a library until you act.
			</p>
			<Problem message={error} />
			{!pending && !error && <p role="status">Loading pending items…</p>}
			{pending &&
				groups.map(({ title, items }) => (
					<Card asChild key={title}>
						<section className="knowledge-pending" aria-label={title}>
							<h2 className="knowledge-subhead">
								{title} <small className="knowledge-note">{items.length}</small>
							</h2>
							{items.length === 0 ? (
								<p className="hint">Nothing waiting.</p>
							) : (
								<ul className="items">
									{items.map((item) => (
										<PendingRow
											key={item.id}
											item={item}
											library={libraries.find((l) => l.id === item.library)}
											open={open}
										/>
									))}
								</ul>
							)}
						</section>
					</Card>
				))}
		</KnowledgePane>
	);
}
