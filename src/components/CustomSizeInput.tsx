import { useEffect, useState } from 'react';
import { useI18n } from '../i18n';
import { getMegapixels, parseSize, toValidSide } from '../utils/imageSize';

interface CustomSizeInputProps {
  value: string;
  onChange: (size: string) => void;
}

/** Width and height fields. Typed values are rounded to valid ones, which is what gets sent. */
export function CustomSizeInput({ value, onChange }: CustomSizeInputProps) {
  const { t } = useI18n();
  const sides = parseSize(value) ?? [1024, 1024];
  const [texts, setTexts] = useState(sides.map(String));

  // Follow changes made elsewhere, such as loading a history entry
  useEffect(() => {
    setTexts(prev => prev.map((text, i) => toValidSide(text) === sides[i] ? text : String(sides[i])));
  }, [value]);

  const handleChange = (index: number, input: string) => {
    const text = input.replace(/\D/g, '').slice(0, 5);
    setTexts(prev => prev.map((old, i) => i === index ? text : old));
    const side = toValidSide(text);
    if (side !== null) {
      onChange(sides.map((old, i) => i === index ? side : old).join('x'));
    }
  };

  const renderSide = (index: number, label: string) => (
    <input
      type="text"
      inputMode="numeric"
      aria-label={label}
      title={label}
      placeholder={label}
      value={texts[index]}
      onChange={(e) => handleChange(index, e.target.value)}
      onBlur={() => setTexts(sides.map(String))}
      className="form-input-sm"
    />
  );

  return (
    <div className="space-y-1">
      <div className="flex items-center gap-2">
        {renderSide(0, t.operationOptions.width)}
        <span className="text-slate-500 dark:text-slate-400">×</span>
        {renderSide(1, t.operationOptions.height)}
      </div>
      <p className="text-xs text-slate-500 dark:text-slate-400">
        {sides.join(' × ')} · {getMegapixels(value)} · {t.operationOptions.sizeHint}
      </p>
    </div>
  );
}
