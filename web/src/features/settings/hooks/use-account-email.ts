import { useEffect, useState } from "react";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type { AccountEmail } from "../../../lib/workspace/onboarding.ts";
import { failure, type Report } from "../../../utils/report.ts";

export function useAccountEmail(server: WorkspaceClient, report: Report) {
	const [verified, setVerified] = useState<{
		server: WorkspaceClient;
		account: AccountEmail;
	}>();
	useEffect(() => {
		if (!server.supportsAccountMetadata) return;
		let active = true;
		void server.call("account_email", {}).then(
			(account) => {
				if (active && !server.signal.aborted) setVerified({ server, account });
			},
			(error) => {
				if (active && !server.signal.aborted) report(failure(error));
			},
		);
		return () => {
			active = false;
		};
	}, [server, report]);
	return {
		account:
			verified?.server === server && !server.signal.aborted
				? verified.account
				: undefined,
		update: (account: AccountEmail) => {
			if (!server.signal.aborted) setVerified({ server, account });
		},
	};
}
