// Button component
import { greet } from '../utils/greet';

interface ButtonProps {
  label: string;
  onClick: () => void;
  disabled?: boolean;
}

export function Button(props: ButtonProps) {
  const handleClick = () => {
    if (props.disabled) {
      return;
    }
    props.onClick();
  };

  return <button onClick={handleClick}>{props.label}</button>;
}
