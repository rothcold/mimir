const owner = "rothcoldWorkspaceDevice";

export function clearWorkspaceRoute() {
	history.replaceState(null, "", location.pathname);
}

export function workspaceHash(deviceId: string | undefined) {
	const previous = history.state?.[owner];
	return previous !== undefined && previous !== deviceId
		? ""
		: location.hash.slice(1);
}

export function claimWorkspaceRoute(deviceId: string | undefined) {
	if (history.state?.[owner] !== undefined && history.state[owner] !== deviceId)
		clearWorkspaceRoute();
	if (deviceId) history.replaceState({ [owner]: deviceId }, "");
	return location.hash.slice(1);
}
