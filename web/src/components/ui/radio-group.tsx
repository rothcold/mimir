import { Radio } from "@base-ui/react/radio";
import { RadioGroup as Group } from "@base-ui/react/radio-group";
export function RadioGroup(props: Group.Props<string>) {
	return <Group data-slot="radio-group" {...props} />;
}
export function RadioGroupItem(props: Radio.Root.Props) {
	return <Radio.Root data-slot="radio-group-item" {...props} />;
}
