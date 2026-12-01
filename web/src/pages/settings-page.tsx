import {
	ProfileSettings,
	type useWorkspaceProfile,
} from "../features/profile/index.ts";
import { DeviceSettings } from "../features/settings/index.ts";
import type { WorkspaceClient } from "../lib/workspace/client.ts";
import type { Report } from "../utils/report.ts";
export function SettingsPage({
	server,
	report,
	logout,
	changeServer,
	profile,
	mediaClient,
}: {
	server: WorkspaceClient;
	report: Report;
	logout: Report;
	changeServer?: () => void;
	profile: ReturnType<typeof useWorkspaceProfile>;
	mediaClient: WorkspaceClient;
}) {
	return (
		<DeviceSettings
			server={server}
			report={report}
			logout={logout}
			changeServer={changeServer}
		>
			<ProfileSettings
				profile={profile.profile}
				server={server}
				base={mediaClient}
				onProfile={profile.setProfile}
				report={report}
			/>
		</DeviceSettings>
	);
}
