import {
	Command,
	CommandItem,
	CommandList,
} from "../../../components/ui/command.tsx";
import type { Editor } from "@tiptap/core";
import type { Node as ProseMirrorNode } from "@tiptap/pm/model";
import type { EditorState, Transaction } from "@tiptap/pm/state";
import { useCallback, useLayoutEffect, useRef, useState } from "react";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";

type SlashCatalog = { commands: string[]; skills: string[] };
type CatalogState = { server: WorkspaceClient; catalog: SlashCatalog | null };
const groups = [
	{ key: "commands", label: "Commands" },
	{ key: "skills", label: "Skills" },
] as const;

function isEmptyParagraph(doc: ProseMirrorNode) {
	return (
		doc.childCount === 1 &&
		doc.firstChild?.type.name === "paragraph" &&
		doc.firstChild.childCount === 0
	);
}

function queryAtCursor({ doc, selection, storedMarks }: EditorState) {
	const paragraph = doc.firstChild;
	const text = paragraph?.firstChild;
	return doc.childCount === 1 &&
		paragraph?.type.name === "paragraph" &&
		paragraph.childCount === 1 &&
		text?.isText &&
		!text.marks.length &&
		!storedMarks?.length &&
		selection.empty &&
		selection.from === paragraph.content.size + 1 &&
		/^\/[\da-z_-]*$/i.test(text.text ?? "")
		? (text.text ?? "").slice(1).toLowerCase()
		: null;
}

function catalogNames(value: unknown, limit: number): value is string[] {
	return (
		Array.isArray(value) &&
		value.length <= limit &&
		value.every(
			(item) => typeof item === "string" && /^[a-z0-9_-]{1,64}$/.test(item),
		)
	);
}

function useSlashCatalog(server: WorkspaceClient, open: boolean) {
	const [value, setValue] = useState<CatalogState | null>(null);
	useLayoutEffect(() => {
		setValue(null);
		if (!open) return;
		let current = true;
		let timer: ReturnType<typeof setTimeout>;
		async function refresh() {
			const response = await server.call("slash_catalog", {}).catch(() => null);
			const data = response?.catalog;
			if (!current) return;
			const catalog =
				catalogNames(data?.commands, 128) && catalogNames(data?.skills, 256)
					? data
					: null;
			setValue({ server, catalog });
			timer = setTimeout(refresh, 5000);
		}
		void refresh();
		return () => {
			current = false;
			clearTimeout(timer);
		};
	}, [open, server]);
	return value?.server === server ? value.catalog : undefined;
}

type ApprovalSuggestion = (choice: "once" | "deny") => boolean;

function slashMatches(
	catalog: SlashCatalog | null | undefined,
	query: string | null,
	canSuggestApproval?: ApprovalSuggestion,
) {
	if (!catalog || query === null) return [];
	const matches = groups.map(({ key, label }) => ({
		label,
		names: catalog[key].filter((name) => {
			if (!name.startsWith(query)) return false;
			if (name === "approve" || name === "deny")
				return Boolean(
					canSuggestApproval?.(name === "approve" ? "once" : "deny"),
				);
			return true;
		}),
	}));
	// Promote an exact match ahead of prefixes without separating it from its group.
	const groupIndex = matches.findIndex(({ names }) => names.includes(query));
	if (groupIndex >= 0) {
		const [exact] = matches.splice(groupIndex, 1);
		exact.names.splice(exact.names.indexOf(query), 1);
		exact.names.unshift(query);
		matches.unshift(exact);
	}
	return matches;
}

function useCompositionEnterGuard() {
	const composing = useRef(false);
	const pendingEnd = useRef<ReturnType<typeof setTimeout> | undefined>(
		undefined,
	);
	const clearPendingEnd = useCallback(() => {
		clearTimeout(pendingEnd.current);
		pendingEnd.current = undefined;
	}, []);
	const guardLineBreak = useCallback((event: InputEvent) => {
		// Cancel a native line break, not the IME's composition text or commit.
		if (
			composing.current &&
			(event.inputType === "insertParagraph" ||
				event.inputType === "insertLineBreak")
		) {
			event.preventDefault();
		}
	}, []);
	useLayoutEffect(() => clearPendingEnd, [clearPendingEnd]);
	return {
		isComposing: () => composing.current,
		clearPendingEnd,
		guardLineBreak,
		start() {
			clearPendingEnd();
			composing.current = true;
		},
		end() {
			if (!composing.current) return;
			composing.current = false;
			// Safari can dispatch the confirming Enter after compositionend with
			// isComposing already false. Only guard the immediate, unmodified Enter.
			pendingEnd.current = setTimeout(clearPendingEnd, 0);
		},
		reset() {
			composing.current = false;
			clearPendingEnd();
		},
		guardEnter(viewComposing: boolean, event: KeyboardEvent) {
			// While composing, leave Enter to the browser, not the editor keymap.
			if (
				event.key === "Enter" &&
				(event.isComposing || viewComposing || composing.current)
			) {
				return true;
			}
			const justEnded = pendingEnd.current !== undefined;
			clearPendingEnd();
			if (
				!justEnded ||
				event.key !== "Enter" ||
				event.shiftKey ||
				event.ctrlKey ||
				event.altKey ||
				event.metaKey
			) {
				return false;
			}
			event.preventDefault();
			return true;
		},
	};
}

export function useComposerSlashMenu(
	id: string,
	server: WorkspaceClient,
	blocked: boolean,
	canSuggestApproval?: ApprovalSuggestion,
) {
	const [query, setQuery] = useState<string | null>(null);
	const activeQuery = useRef<string | null>(null);
	const [highlighted, setHighlighted] = useState<string | null>(null);
	const composition = useCompositionEnterGuard();
	const open = query !== null && !blocked;
	const catalog = useSlashCatalog(server, open);
	const menuId = `${id}-slash-options`;
	const listRef = useRef<HTMLDivElement>(null);
	const matches = slashMatches(catalog, query, canSuggestApproval);
	const names = matches.flatMap((group) => group.names);
	const selected = names.length
		? Math.max(0, names.indexOf(highlighted ?? ""))
		: -1;
	const activeValue = names[selected] ?? "";
	const [aria, setAria] = useState<{ list?: string; item?: string }>({});

	const change = useCallback((next: string | null) => {
		if (next === activeQuery.current) return;
		activeQuery.current = next;
		setQuery(next);
		setHighlighted(null);
	}, []);

	function select(editor: Editor | null, name: string) {
		if (
			!editor?.isEditable ||
			editor.view.composing ||
			composition.isComposing()
		)
			return;
		const query = activeQuery.current;
		if (
			query === null ||
			query !== queryAtCursor(editor.state) ||
			!name.startsWith(query)
		)
			return;
		change(null);
		editor
			.chain()
			.focus()
			.insertContentAt({ from: 1, to: editor.state.selection.from }, `/${name}`)
			.run();
	}

	function onTransaction(editor: Editor, transaction: Transaction) {
		if (
			!editor.isEditable ||
			composition.isComposing() ||
			transaction.getMeta("composition") !== undefined
		) {
			change(null);
			return;
		}
		const next = queryAtCursor(editor.state);
		if (activeQuery.current !== null) change(next);
		else if (
			next === "" &&
			transaction.docChanged &&
			!transaction.getMeta("paste") &&
			!transaction.getMeta("uiEvent") &&
			isEmptyParagraph(transaction.before)
		)
			change(next);
	}

	function onKeyDown(editor: Editor | null, event: KeyboardEvent) {
		if (
			activeQuery.current === null ||
			!editor?.isEditable ||
			composition.isComposing() ||
			editor.view.composing
		)
			return false;
		if (event.key === "Escape") {
			event.preventDefault();
			change(null);
			return true;
		}
		if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey)
			return false;
		if (event.key === "ArrowDown" || event.key === "ArrowUp") {
			event.preventDefault();
			const offset = event.key === "ArrowDown" ? 1 : -1;
			if (selected >= 0)
				setHighlighted(
					names[(selected + offset + names.length) % names.length],
				);
			return true;
		}
		if (event.key !== "Enter") return false;
		event.preventDefault();
		if (activeQuery.current === query && selected >= 0)
			select(editor, names[selected]);
		return true;
	}

	useLayoutEffect(() => {
		if (blocked) change(null);
	}, [blocked, change]);
	useLayoutEffect(() => {
		if (!open) return;
		const list = listRef.current;
		const option = Array.from(
			list?.querySelectorAll<HTMLElement>('[role="option"]') ?? [],
		).find((el) => el.dataset.value === activeValue);
		option?.scrollIntoView({ block: "nearest" });
		setAria({ list: list?.id, item: option?.id });
	}, [open, activeValue]);

	return {
		editorAttributes: open
			? {
					...(aria.list && { "aria-controls": aria.list }),
					"aria-autocomplete": "list",
					...(aria.item && { "aria-activedescendant": aria.item }),
				}
			: {},
		onTransaction,
		onKeyDown,
		composition,
		onBlur() {
			composition.reset();
			change(null);
		},
		onCompositionStart() {
			composition.start();
			change(null);
		},
		render(editor: Editor | null) {
			if (!open) return null;
			let status = "No matching commands or skills.";
			if (catalog === undefined) status = "Loading Gateway suggestions…";
			if (catalog === null)
				status =
					"Gateway suggestions unavailable. You can still type commands manually.";
			return (
				<Command
					id={menuId}
					className="composer-slash-menu"
					label="Gateway suggestions"
					value={activeValue}
					onValueChange={setHighlighted}
					shouldFilter={false}
					disablePointerSelection
					tabIndex={-1}
				>
					{names.length === 0 && <p role="status">{status}</p>}
					<CommandList
						label="Gateway suggestions"
						ref={listRef}
						hidden={!names.length}
					>
						{matches.map(
							({ label, names: entries }) =>
								entries.length > 0 && (
									<fieldset key={label}>
										<legend>{label}</legend>
										{entries.map((name) => {
											return (
												<CommandItem
													key={name}
													value={name}
													tabIndex={-1}
													onMouseDown={(event) => event.preventDefault()}
													onSelect={() => select(editor, name)}
												>
													/{name}
												</CommandItem>
											);
										})}
									</fieldset>
								),
						)}
					</CommandList>
				</Command>
			);
		},
	};
}
