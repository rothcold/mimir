import { DefaultAgent } from "../features/multi-agent/index.ts";
import {
	ProfileSettings,
	type useWorkspaceProfile,
} from "../features/profile/index.ts";
import {
	DeviceSettings,
	type useAccountEmail,
} from "../features/settings/index.ts";
import type { WorkspaceClient } from "../lib/workspace/client.ts";
import type { Report } from "../utils/report.ts";
export function SettingsPage({
	server,
	report,
	logout,
	changeServer,
	profile,
	mediaClient,
	accountEmail,
}: {
	server: WorkspaceClient;
	report: Report;
	logout: Report;
	changeServer?: () => void;
	profile: ReturnType<typeof useWorkspaceProfile>;
	mediaClient: WorkspaceClient;
	accountEmail: ReturnType<typeof useAccountEmail>;
}) {
	return (
		<DeviceSettings
			server={server}
			report={report}
			logout={logout}
			changeServer={changeServer}
			account={accountEmail.account}
			updateAccount={accountEmail.update}
		>
			<ProfileSettings
				profile={profile.profile}
				server={server}
				base={mediaClient}
				onProfile={profile.setProfile}
				report={report}
			/>
			{server.multiAgent && <DefaultAgent />}
		</DeviceSettings>
	);
}
