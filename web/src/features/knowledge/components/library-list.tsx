import { Archive, BookOpen, Bot, GitPullRequest } from "lucide-react";
import { Button } from "../../../components/ui/button.tsx";
import { Card } from "../../../components/ui/card.tsx";
import type {
	KnowledgeLibrary,
	KnowledgePendingItem,
} from "../../../lib/workspace/knowledge.ts";
import { formatDate, groupLibraries } from "../model/libraries.ts";
import {
	Commit,
	CopyButton,
	KnowledgePane,
	type OpenView,
	Problem,
	StateBadge,
} from "./knowledge-pane.tsx";

export function LibraryFacts({ library }: { library: KnowledgeLibrary }) {
	return (
		<span className="knowledge-facts">
			{library.head ? (
				<>
					main @ <Commit id={library.head} />
					{library.updated_at != null &&
						` · Updated ${formatDate(library.updated_at)}`}
				</>
			) : (
				"Empty library"
			)}
		</span>
	);
}

function EmptyLibrary({
	library,
	open,
}: {
	library: KnowledgeLibrary;
	open: OpenView;
}) {
	return (
		<>
			<p>
				This library is empty. Start with a text file, import a ZIP of a folder,
				or clone it with your own Git key.
			</p>
			<div className="settings-actions">
				<Button
					type="button"
					onClick={() =>
						open({ name: "new", library: library.id, directory: "" })
					}
				>
					New text
				</Button>
				<Button
					variant="outline"
					type="button"
					onClick={() => open({ name: "import", library: library.id })}
				>
					Import
				</Button>
			</div>
			<CloneAddress library={library} />
		</>
	);
}

export function CloneAddress({ library }: { library: KnowledgeLibrary }) {
	return (
		<div className="knowledge-clone">
			<p className="eyebrow">Clone address</p>
			<div className="knowledge-clone-row">
				<code className="knowledge-clone-url">{library.clone_url}</code>
				<CopyButton text={library.clone_url} label="Copy" />
			</div>
			<p className="hint">
				The address contains no credentials. Add your public key in Settings ›
				10 Git keys before you clone.
			</p>
		</div>
	);
}

function LibraryCard({
	library,
	label,
	pending,
	open,
}: {
	library: KnowledgeLibrary;
	label: string;
	pending: number;
	open: OpenView;
}) {
	return (
		<Card asChild>
			<article className="knowledge-library" aria-label={library.name}>
				<p className="knowledge-library-label">
					{library.kind === "global" ? (
						<BookOpen size={18} aria-hidden="true" />
					) : (
						<Bot size={18} aria-hidden="true" />
					)}
					{label}
				</p>
				<div className="knowledge-title-row">
					<h2 className="knowledge-subhead">
						<bdi>{library.name}</bdi>
					</h2>
					{library.kind === "global" ? (
						<StateBadge tone="neutral">Yours</StateBadge>
					) : (
						<StateBadge tone="success">Bound</StateBadge>
					)}
				</div>
				{library.kind === "global" && (
					<p>
						Shared across your threads and agents. Only you publish here; agent
						changes arrive as proposals.
					</p>
				)}
				{library.head ? (
					<>
						<LibraryFacts library={library} />
						<div className="settings-actions">
							<Button
								type="button"
								onClick={() => open({ name: "browse", library: library.id })}
							>
								Open library
							</Button>
							<CopyButton text={library.clone_url} label="Copy clone address" />
							{pending > 0 && (
								<Button
									variant="ghost"
									type="button"
									onClick={() => open({ name: "pending" })}
								>
									{pending} pending
								</Button>
							)}
						</div>
					</>
				) : (
					<EmptyLibrary library={library} open={open} />
				)}
			</article>
		</Card>
	);
}

export function LibraryList({
	agentLabels,
	libraries,
	pending,
	error,
	open,
}: {
	agentLabels?: ReadonlyMap<string, string>;
	libraries: KnowledgeLibrary[] | undefined;
	pending: KnowledgePendingItem[] | undefined;
	error: string;
	open: OpenView;
}) {
	const { global, bound, unbound } = groupLibraries(libraries ?? []);
	const count = (id: string) =>
		pending?.filter((item) => item.library === id).length ?? 0;
	return (
		<KnowledgePane
			trail={[]}
			title="Libraries"
			actions={
				<Button
					variant="outline"
					type="button"
					onClick={() => open({ name: "pending" })}
				>
					<GitPullRequest size={16} aria-hidden="true" />
					Pending{pending?.length ? ` (${pending.length})` : ""}
				</Button>
			}
		>
			<Problem message={error} />
			{!libraries && !error && <p role="status">Loading libraries…</p>}
			{libraries && (
				<div className="knowledge-libraries">
					{global && (
						<LibraryCard
							library={global}
							label="Global library"
							pending={count(global.id)}
							open={open}
						/>
					)}
					{agentLabels ? (
						libraries
							.filter((library) => library.kind === "agent" && library.bound)
							.map((library) => (
								<LibraryCard
									key={library.id}
									library={library}
									label={agentLabels.get(library.id) ?? "Agent library"}
									pending={count(library.id)}
									open={open}
								/>
							))
					) : bound ? (
						<LibraryCard
							library={bound}
							label="Current agent library"
							pending={count(bound.id)}
							open={open}
						/>
					) : (
						<Card asChild>
							<article className="knowledge-library">
								<p className="knowledge-library-label">
									<Bot size={18} aria-hidden="true" />
									Current agent library
								</p>
								<p>
									No Agent library is bound. Connect an agent in Settings › 04
									Connect agent and choose its library.
								</p>
							</article>
						</Card>
					)}
				</div>
			)}
			{libraries && (
				<Card asChild>
					<section
						className="knowledge-library knowledge-unbound"
						aria-labelledby="knowledge-unbound"
					>
						<h2 className="knowledge-library-label" id="knowledge-unbound">
							<Archive size={17} aria-hidden="true" />
							Unbound agent libraries
						</h2>
						<p>
							Not connected to any agent. You can still read and edit them
							{agentLabels ? "." : ", or link one when you pair an agent."}
						</p>
						{unbound.length === 0 ? (
							<p className="hint">None.</p>
						) : (
							<ul className="items">
								{unbound.map((library) => (
									<li key={library.id} className="device-row">
										<div>
											<p>
												<bdi>{library.name}</bdi>{" "}
												<StateBadge tone="neutral">Unbound</StateBadge>
											</p>
											<LibraryFacts library={library} />
										</div>
										<Button
											variant="outline"
											type="button"
											aria-label={`Open ${library.name}`}
											onClick={() =>
												open({ name: "browse", library: library.id })
											}
										>
											Open
										</Button>
									</li>
								))}
							</ul>
						)}
					</section>
				</Card>
			)}
		</KnowledgePane>
	);
}
