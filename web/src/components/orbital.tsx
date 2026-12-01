import { useId } from "react";
import type { Chat } from "../lib/workspace/models.ts";
import { isPlainLinkClick } from "../utils/link-click.ts";

export function MeridianMark() {
	return <span className="meridian-mark" aria-hidden="true" />;
}

// Plot the first three visible entries in directory order. The full list remains available below.
export function OrbitalPlate({
	directory,
}: {
	directory?: {
		threads: readonly Chat[];
		unread: ReadonlyMap<string, number>;
		open: (chat: Chat) => void;
	};
}) {
	const id = useId();
	const points = directory?.threads.slice(0, 3) ?? [];
	return (
		<div
			className={
				directory
					? "orbital-plate directory-plot"
					: "orbital-plate survey-plate"
			}
		>
			<svg className="plot-field" aria-hidden="true">
				<defs>
					<pattern id={id} width="32" height="32" patternUnits="userSpaceOnUse">
						<path className="plot-grid" d="M32 0H0V32" />
					</pattern>
				</defs>
				<rect width="100%" height="100%" fill={`url(#${id})`} />
			</svg>
			<svg
				className="plot-field"
				aria-hidden="true"
				viewBox="0 0 600 200"
				preserveAspectRatio="none"
			>
				<defs>
					<pattern
						id={`${id}-stars`}
						width="137"
						height="117"
						patternUnits="userSpaceOnUse"
					>
						<path
							className="plot-star"
							d="M3 41h1 M15 15h.7 M26 34h.9 M36 94h1 M53 70h1 M73 99h.9 M82 24h.6 M91 32h1.2 M103 88h1 M119 10h.9 M132 104h1"
						/>
					</pattern>
				</defs>
				<rect width="600" height="200" fill={`url(#${id}-stars)`} />
				<g className="plot-orbits">
					{[85, 170, 270].map((r) => (
						<ellipse key={r} cx="308" cy="111" rx={r} ry={r * 0.48} />
					))}
				</g>
				{(!directory || points.length > 0) && (
					<path
						className="plot-route"
						d={
							!directory || points.length === 3
								? "M0 181 108 140 306 90 480 108 600 38"
								: points.length === 2
									? "M0 181 108 140 306 90"
									: "M0 181 108 140"
						}
					/>
				)}
				<path
					className="plot-ticks"
					d="M3 14V3h12m570 0h12v11M3 186v11h12m570 0h12v-11"
				/>
			</svg>
			{!directory && (
				<div className="survey-dial" aria-hidden="true">
					<span className="survey-dial-ring" />
					<MeridianMark />
				</div>
			)}
			<span className="plot-caption">
				{directory
					? `Thread plot / ${String(directory.threads.length).padStart(2, "0")}`
					: "Rothcold / Celestial index"}
			</span>
			{points.map((chat, i) => (
				<a
					key={chat.id}
					className="plot-waypoint"
					data-unread={directory?.unread.has(chat.id)}
					href={`#${chat.id}`}
					aria-label={`Open plotted thread: ${chat.title}`}
					title={chat.title}
					onClick={(e) => {
						if (isPlainLinkClick(e)) directory?.open(chat);
					}}
				>
					<span className="plot-pin" />
					<span className="plot-label">
						{String(i + 1).padStart(2, "0")}
						<span> / {chat.title}</span>
					</span>
				</a>
			))}
		</div>
	);
}
