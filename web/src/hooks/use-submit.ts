import { type SubmitEvent, useRef, useState } from "react";
import { failure, type Report } from "../utils/report.ts";
export function useSubmit(report: Report) {
	const [busy, setBusy] = useState(false);
	const submitting = useRef(false);
	function submit(action: (form: HTMLFormElement) => Promise<void>) {
		return async (e: SubmitEvent<HTMLFormElement>) => {
			e.preventDefault();
			if (submitting.current) return;
			submitting.current = true;
			setBusy(true);
			report("");
			const form = e.currentTarget;
			try {
				await action(form);
			} catch (e) {
				if (form.isConnected) report(failure(e));
			} finally {
				submitting.current = false;
				setBusy(false);
			}
		};
	}
	return { busy, submit };
}
