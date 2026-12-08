import { useEffect, useState } from "react";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type { Profile } from "../../../lib/workspace/models.ts";
import { failure, type Report } from "../../../utils/report.ts";
export function useWorkspaceProfile(
	server: WorkspaceClient,
	report: Report,
	view: "settings" | "thread" | "other",
) {
	const [profile, setProfile] = useState<Profile>();
	useEffect(() => {
		let active = true;
		let timer: number;
		async function refresh() {
			try {
				if (view === "settings") {
					const value = await server.profile();
					if (active) setProfile(value);
				} else if (
					view === "thread" &&
					document.visibilityState === "visible"
				) {
					const {
						profile: { owner, agent },
					} = await server.call("profile", {});
					if (active)
						setProfile((previous) =>
							previous &&
							previous.owner.name === owner.name &&
							previous.owner.avatar === owner.avatar &&
							previous.agent.name === agent.name &&
							previous.agent.avatar === agent.avatar
								? previous
								: { owner, agent, backends: previous?.backends ?? [] },
						);
				}
			} catch (error) {
				if (active) report(failure(error));
			} finally {
				if (active && view === "thread" && !server.signal.aborted)
					timer = window.setTimeout(refresh, 4000);
			}
		}
		void refresh();
		return () => {
			active = false;
			clearTimeout(timer);
		};
	}, [server, report, view]);
	return { profile, setProfile };
}
