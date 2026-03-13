import { greet } from '../utils/greet';

describe('greet utility', () => {
  it('returns greeting', () => {
    expect(greet('world')).toBe('Hello, world!');
  });

  it('handles empty string', () => {
    expect(greet('')).toBe('Hello, !');
  });

  test('type is string', () => {
    expect(typeof greet('test')).toBe('string');
  });
});
