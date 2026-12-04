import { Button } from "../../../components/ui/button.tsx";
import { Input } from "../../../components/ui/input.tsx";
import {
	type SubmitEventHandler,
	type RefObject,
	useEffect,
	useRef,
	useState,
} from "react";
import { WorkspaceIcon } from "../../../components/workspace-icon.tsx";
import { useSubmit } from "../../../hooks/use-submit.ts";
import type { Archived, Channel } from "../../../lib/workspace/models.ts";
import type { Report } from "../../../utils/report.ts";

type ThreadEditForm = {
	busy: boolean;
	change: (value: string) => void;
	close: () => void;
	save: SubmitEventHandler<HTMLFormElement>;
};

function RenameThreadForm({
	draft,
	input,
	busy,
	change,
	close,
	save,
}: ThreadEditForm & {
	draft: string;
	input: RefObject<HTMLInputElement | null>;
}) {
	const value = draft.trim();
	return (
		<form method="post" onSubmit={save}>
			<label htmlFor="thread-title">Thread title (1–80 characters)</label>
			<Input
				ref={input}
				id="thread-title"
				value={draft}
				required
				disabled={busy}
				onChange={(e) => change(e.target.value)}
				onKeyDown={(e) => {
					if (e.key === "Escape" && !e.nativeEvent.isComposing) {
						e.preventDefault();
						close();
					}
				}}
			/>
			<div className="rename-actions">
				<Button
					type="submit"
					disabled={busy || !value || [...value].length > 80}
				>
					Save title
				</Button>
				<Button variant="ghost" type="button" disabled={busy} onClick={close}>
					Cancel
				</Button>
			</div>
		</form>
	);
}

function MoveThreadForm({
	destination,
	current,
	channels,
	select,
	busy,
	change,
	close,
	save,
}: ThreadEditForm & {
	destination: string;
	current: string;
	channels: Channel[];
	select: RefObject<HTMLSelectElement | null>;
}) {
	return (
		<form
			method="post"
			onSubmit={save}
			onKeyDown={(event) => {
				if (!busy && event.key === "Escape" && !event.nativeEvent.isComposing) {
					event.preventDefault();
					close();
				}
			}}
		>
			<label htmlFor="move-category">Move to category</label>
			<select
				id="move-category"
				ref={select}
				value={destination}
				disabled={busy}
				onChange={(event) => change(event.currentTarget.value)}
			>
				{channels.map((item) => (
					<option key={item.id} value={item.id}>
						{item.name}
					</option>
				))}
			</select>
			<div className="rename-actions">
				<Button type="submit" disabled={busy || destination === current}>
					<WorkspaceIcon name="send" /> Move
				</Button>
				<Button variant="outline" type="button" disabled={busy} onClick={close}>
					Cancel
				</Button>
			</div>
		</form>
	);
}

export function ThreadTitle({
	title,
	sequence,
	channel,
	channels,
	markRead,
	setControlsOpen,
	rename,
	move,
	archive,
	archived,
	archiveReason,
	report,
}: {
	title: string;
	sequence?: string;
	channel: Channel;
	channels: Channel[];
	move: (channel: string) => Promise<void>;
	archive: (archived: boolean) => Promise<void>;
	archived: Archived;
	archiveReason: string;
	markRead?: () => void;
	setControlsOpen: (open: boolean) => void;
	rename: (title: string) => Promise<void>;
	report: Report;
}) {
	const controls = useRef<HTMLDialogElement>(null);
	const [draft, setDraft] = useState<string | null>(null);
	const [destination, setDestination] = useState<string | null>(null);
	const moveTrigger = useRef<HTMLButtonElement>(null);
	const moveSelect = useRef<HTMLSelectElement>(null);
	const input = useRef<HTMLInputElement>(null);
	const trigger = useRef<HTMLButtonElement>(null);
	const { busy, submit } = useSubmit(report);
	const editing = draft !== null;
	useEffect(() => {
		if (editing) input.current?.select();
	}, [editing]);
	const moving = destination !== null;
	useEffect(() => {
		if (moving) moveSelect.current?.focus();
	}, [moving]);
	function closeMove() {
		setDestination(null);
		moveTrigger.current?.focus();
	}
	function close() {
		setDraft(null);
		trigger.current?.focus();
	}
	return (
		<>
			<p className="eyebrow">
				{channel.name} / Thread{sequence && ` ${sequence}`}
			</p>
			<h1 id="thread-heading" tabIndex={-1}>
				{title}
			</h1>
			<Button
				variant="ghost"
				type="button"
				className="pane-options"
				aria-haspopup="dialog"
				aria-label="Thread controls"
				onClick={() => {
					controls.current?.showModal();
					setControlsOpen(true);
				}}
			>
				<WorkspaceIcon name="more" />
			</Button>
			<div className="thread-bar">
				<a
					className="thread-back quiet"
					href={`#channel/${channel.id}`}
					aria-label={`Back to ${channel.name}`}
				>
					<WorkspaceIcon name="back" /> Back to {channel.name}
				</a>
				<span className="log-label">Conversation log</span>
			</div>
			<dialog
				className="thread-controls"
				aria-label="Thread controls"
				ref={controls}
				onClose={() => {
					setDraft(null);
					setDestination(null);
					setControlsOpen(false);
				}}
				onPointerDown={(event) => {
					if (event.target !== event.currentTarget) return;
					const box = event.currentTarget.getBoundingClientRect();
					if (
						event.clientX < box.left ||
						event.clientX >= box.right ||
						event.clientY < box.top ||
						event.clientY >= box.bottom
					)
						event.currentTarget.close();
				}}
			>
				<div className="controls-head">
					<span className="eyebrow">Thread / Controls</span>
					<Button
						variant="ghost"
						type="button"
						className="icon-button"
						aria-label="Close controls"
						onClick={() => controls.current?.close()}
					>
						<WorkspaceIcon name="close" />
					</Button>
				</div>
				<h2>{title}</h2>
				<div className="thread-tools">
					<Button
						variant="ghost"
						ref={trigger}
						className="quiet thread-action"
						type="button"
						aria-expanded={editing}
						aria-disabled={busy}
						onClick={() => {
							if (busy) return;
							if (editing) close();
							else {
								setDestination(null);
								setDraft(title);
							}
						}}
					>
						<WorkspaceIcon name="rename" /> Rename thread
					</Button>
					<form
						className="thread-archive"
						method="post"
						onSubmit={submit(async () => {
							await archive(!archived);
							controls.current?.close();
						})}
					>
						<Button
							variant="ghost"
							className="thread-action"
							type="submit"
							aria-disabled={busy}
						>
							<WorkspaceIcon name="archive" />
							{archived ? "Restore thread" : "Archive thread"}
						</Button>
					</form>
					{!archiveReason && (
						<Button
							variant="ghost"
							ref={moveTrigger}
							className="quiet thread-action"
							type="button"
							aria-expanded={moving}
							aria-disabled={busy}
							onClick={() => {
								if (busy) return;
								if (moving) closeMove();
								else {
									setDraft(null);
									setDestination(channel.id);
								}
							}}
						>
							<WorkspaceIcon name="send" /> Move thread
						</Button>
					)}
					{markRead && (
						<Button
							variant="ghost"
							className="thread-action"
							type="button"
							onClick={markRead}
						>
							Mark thread read
						</Button>
					)}
				</div>
				{draft !== null && (
					<RenameThreadForm
						draft={draft}
						busy={busy}
						input={input}
						change={setDraft}
						close={close}
						save={submit(async () => {
							await rename(draft.trim());
							controls.current?.close();
						})}
					/>
				)}
				{!archiveReason && destination !== null && (
					<MoveThreadForm
						destination={destination}
						current={channel.id}
						channels={channels}
						busy={busy}
						select={moveSelect}
						change={setDestination}
						close={closeMove}
						save={submit(async () => {
							await move(destination);
							controls.current?.close();
						})}
					/>
				)}
			</dialog>
		</>
	);
}
