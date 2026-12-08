import { Select as Primitive } from "@base-ui/react/select";
import { Check, ChevronDown } from "lucide-react";
import type { Ref } from "react";

type Option = { value: string; label: string };
export function Select({
	id,
	value,
	options,
	onValueChange,
	disabled,
	required,
	placeholder,
	ref,
}: {
	id: string;
	value: string;
	options: Option[];
	onValueChange: (value: string) => void;
	disabled?: boolean;
	required?: boolean;
	placeholder?: string;
	ref?: Ref<HTMLButtonElement>;
}) {
	return (
		<Primitive.Root
			items={options}
			value={value || null}
			onValueChange={(next) => {
				if (next !== null) onValueChange(next);
			}}
			disabled={disabled}
			required={required}
		>
			<Primitive.Trigger id={id} ref={ref} data-slot="select-trigger">
				<Primitive.Value data-slot="select-value" placeholder={placeholder} />
				<Primitive.Icon>
					<ChevronDown size={16} />
				</Primitive.Icon>
			</Primitive.Trigger>
			<Primitive.Portal>
				<Primitive.Positioner
					className="select-positioner"
					alignItemWithTrigger={false}
					sideOffset={4}
				>
					<Primitive.Popup data-slot="select-content">
						<Primitive.List>
							{options.map((option) => (
								<Primitive.Item
									key={option.value}
									value={option.value}
									data-slot="select-item"
									data-value={option.value}
								>
									<Primitive.ItemText>{option.label}</Primitive.ItemText>
									<Primitive.ItemIndicator>
										<Check size={16} />
									</Primitive.ItemIndicator>
								</Primitive.Item>
							))}
						</Primitive.List>
					</Primitive.Popup>
				</Primitive.Positioner>
			</Primitive.Portal>
		</Primitive.Root>
	);
}
