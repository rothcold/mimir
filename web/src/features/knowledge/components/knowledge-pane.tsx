import { createContext, type ReactNode, useContext, useState } from "react";
import { Badge } from "../../../components/ui/badge.tsx";
import { Button } from "../../../components/ui/button.tsx";
import type {
	KnowledgeLibrary,
	KnowledgeLine,
} from "../../../lib/workspace/knowledge.ts";
import { shortCommit } from "../model/libraries.ts";

export type KnowledgeView =
	| { name: "libraries" }
	| { name: "browse"; library: string }
	| { name: "file"; library: string; path: string }
	| { name: "new"; library: string; directory: string }
	| { name: "import"; library: string }
	| { name: "pending" }
	| { name: "proposal"; id: string }
	| { name: "conflict"; id: string };
export type OpenView = (view: KnowledgeView) => void;
/** Navigation shown above every knowledge view, supplied by the page. */
export const KnowledgeNavigation = createContext<{
	back: ReactNode;
	tree?: ReactNode;
}>({ back: null });

export function KnowledgePane({
	trail,
	title,
	actions,
	className,
	children,
}: {
	trail: string[];
	title: ReactNode;
	actions?: ReactNode;
	className?: string;
	children: ReactNode;
}) {
	const { back, tree } = useContext(KnowledgeNavigation);
	return (
		<section
			className={`pane knowledge-pane${className ? ` ${className}` : ""}`}
		>
			<div className="pane-head knowledge-head">
				{back}
				<div>
					<p className="eyebrow">
						{["Workspace", "Knowledge", ...trail].join(" / ")}
					</p>
					<h1>{title}</h1>
				</div>
				{actions && <div className="knowledge-actions">{actions}</div>}
			</div>
			{tree ? (
				<div className="knowledge-split">
					<aside className="knowledge-sidebar">{tree}</aside>
					<div className="pane-scroll">{children}</div>
				</div>
			) : (
				<div className="pane-scroll">{children}</div>
			)}
		</section>
	);
}

export function LibraryBadge({
	library,
}: {
	library: KnowledgeLibrary | undefined;
}) {
	return (
		<Badge className="knowledge-badge" data-kind={library?.kind}>
			<bdi>{library?.name ?? "Library"}</bdi>
		</Badge>
	);
}

export function StateBadge({
	tone,
	children,
}: {
	tone: "neutral" | "success" | "warning" | "danger";
	children: ReactNode;
}) {
	return (
		<Badge className="knowledge-state" data-tone={tone}>
			{children}
		</Badge>
	);
}

export function Commit({ id }: { id: string | null | undefined }) {
	return id ? (
		<code className="knowledge-commit" title={id}>
			{shortCommit(id)}
		</code>
	) : null;
}

export function DiffLines({ lines }: { lines: KnowledgeLine[] }) {
	if (!lines.length) return <p className="hint">No text changes.</p>;
	return (
		<pre className="knowledge-diff">
			{lines.map((line, index) => (
				<span
					// Diff lines have no identity beyond their position.
					// biome-ignore lint/suspicious/noArrayIndexKey: stable for one rendered diff.
					key={index}
					data-kind={line.kind}
				>
					<span aria-hidden="true">
						{line.kind === "added" ? "+" : line.kind === "removed" ? "−" : " "}
					</span>
					<span className="sr-only">
						{line.kind === "added"
							? "Added: "
							: line.kind === "removed"
								? "Removed: "
								: ""}
					</span>
					{line.text || " "}
					{"\n"}
				</span>
			))}
		</pre>
	);
}

export function CopyButton({ text, label }: { text: string; label: string }) {
	const [state, setState] = useState<"idle" | "copied" | "failed">("idle");
	return (
		<Button
			variant="outline"
			type="button"
			onClick={() =>
				void navigator.clipboard.writeText(text).then(
					() => setState("copied"),
					() => setState("failed"),
				)
			}
		>
			{state === "copied"
				? "Copied"
				: state === "failed"
					? "Copy failed"
					: label}
		</Button>
	);
}

export function Problem({ message }: { message: string }) {
	return message ? (
		<p className="knowledge-problem" role="alert">
			{message}
		</p>
	) : null;
}
