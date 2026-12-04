import { useId, type ReactNode } from 'react';
import { CircleAlert } from '../../assets/work-flow-action-icons';

interface FieldAttributes {
  id: string;
  'aria-describedby'?: string;
  'aria-invalid'?: true;
}

interface FormFieldProps {
  label: string;
  accessory?: ReactNode;
  hint?: string;
  error?: string;
  children: (attrs: FieldAttributes) => ReactNode;
}

export function FormField({ label, accessory, hint, error, children }: FormFieldProps) {
  const id = useId();
  const detail = error || hint;
  const detailId = detail ? id + '-detail' : undefined;

  return (
    <div className="wf-field">
      <div className="wf-field__heading">
        <label className="wf-field__label" htmlFor={id}>
          {label}
        </label>
        {accessory}
      </div>
      {children({ id, 'aria-describedby': detailId, 'aria-invalid': error ? true : undefined })}
      {detail && (
        <p className="wf-field__detail" id={detailId} role={error ? 'alert' : undefined}>
          {error && <CircleAlert size={14} aria-hidden="true" />}
          <span>{detail}</span>
        </p>
      )}
    </div>
  );
}
