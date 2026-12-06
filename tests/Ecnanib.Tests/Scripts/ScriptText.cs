using System.Text;

namespace Ecnanib.Tests.Scripts;

/// <summary>A script as the rules read it: what it does, and the texts that it holds.</summary>
/// <param name="Code">The script without what it says about itself: its comments are gone, and everything else is as it was written.</param>
/// <param name="Literals">
/// The texts that it holds between quotes and between backticks, each without its quotes. Where
/// a text between backticks takes a value in, a <c>0</c> stands for the value.
/// </param>
internal sealed record ReadScript(string Code, IReadOnlyList<string> Literals);

/// <summary>
/// Reads a script as far as <see cref="ScriptRules"/> needs it: it tells a comment, a text, and
/// a pattern apart from the code around them, so that a quote in a comment opens no text, and
/// two slashes in a text open no comment. It runs nothing, and knows nothing else of the
/// language.
/// </summary>
internal static class ScriptText
{
    // After one of these a slash begins a pattern, and after anything else it divides.
    private const string BeforeAPattern = "(,=:[!&|?{};+-*%<>~^";

    private static readonly HashSet<string> WordsBeforeAPattern =
        new(StringComparer.Ordinal) { "return", "typeof", "case", "in", "of", "delete", "void", "throw", "new", "else", "do", "instanceof" };

    /// <summary>A script, read.</summary>
    public static ReadScript Read(string script)
    {
        ArgumentNullException.ThrowIfNull(script);

        var reader = new Reader(script);
        reader.Code(inAValue: false);

        return new ReadScript(reader.Written.ToString(), reader.Literals);
    }

    private sealed class Reader(string text)
    {
        private int _at;

        public StringBuilder Written { get; } = new();

        public List<string> Literals { get; } = [];

        /// <summary>Reads code to its end, or, inside a value that a text takes in, to the brace that closes the value.</summary>
        public void Code(bool inAValue)
        {
            var braces = 0;

            while (_at < text.Length)
            {
                var sign = text[_at];
                var next = _at + 1 < text.Length ? text[_at + 1] : '\0';

                if (sign == '/' && next == '/')
                {
                    // A comment to the end of its line: the line ends as it did.
                    while (_at < text.Length && text[_at] != '\n')
                    {
                        _at++;
                    }
                }
                else if (sign == '/' && next == '*')
                {
                    var end = text.IndexOf("*/", _at + 2, StringComparison.Ordinal);

                    _at = end < 0 ? text.Length : end + 2;
                    Written.Append(' ');
                }
                else if (sign is '"' or '\'')
                {
                    Quoted(sign);
                }
                else if (sign == '`')
                {
                    Backticked();
                }
                else if (sign == '/' && PatternMayBegin())
                {
                    Pattern();
                }
                else if (inAValue && sign == '}' && braces == 0)
                {
                    return;
                }
                else
                {
                    braces += inAValue && sign == '{' ? 1 : inAValue && sign == '}' ? -1 : 0;
                    Written.Append(sign);
                    _at++;
                }
            }
        }

        /// <summary>A text between two quotes of one kind.</summary>
        private void Quoted(char quote)
        {
            var said = new StringBuilder();
            var from = _at++;

            while (_at < text.Length && text[_at] != quote && text[_at] != '\n')
            {
                said.Append(text[_at] == '\\' && _at + 1 < text.Length ? Escaped(text[++_at]) : text[_at]);
                _at++;
            }

            _at = Math.Min(_at + 1, text.Length);
            Written.Append(text, from, _at - from);
            Literals.Add(said.ToString());
        }

        /// <summary>A text between backticks, with the values that it takes in.</summary>
        private void Backticked()
        {
            var said = new StringBuilder();

            Written.Append(text[_at++]);

            while (_at < text.Length && text[_at] != '`')
            {
                if (text[_at] == '\\' && _at + 1 < text.Length)
                {
                    Written.Append(text, _at, 2);
                    said.Append(Escaped(text[_at + 1]));
                    _at += 2;
                }
                else if (text[_at] == '$' && _at + 1 < text.Length && text[_at + 1] == '{')
                {
                    // A value: code of its own, with texts of its own, to the brace that closes it.
                    Written.Append("${");
                    said.Append('0');
                    _at += 2;
                    Code(inAValue: true);

                    if (_at < text.Length)
                    {
                        Written.Append(text[_at++]);
                    }
                }
                else
                {
                    Written.Append(text[_at]);
                    said.Append(text[_at++]);
                }
            }

            if (_at < text.Length)
            {
                Written.Append(text[_at++]);
            }

            Literals.Add(said.ToString());
        }

        /// <summary>A pattern between two slashes, with what follows it. It is no text: nobody is shown it.</summary>
        private void Pattern()
        {
            var from = _at++;
            var inAClass = false;

            while (_at < text.Length && text[_at] != '\n' && (inAClass || text[_at] != '/'))
            {
                if (text[_at] == '\\')
                {
                    _at++;
                }
                else if (text[_at] is '[' or ']')
                {
                    inAClass = text[_at] == '[';
                }

                _at++;
            }

            _at = Math.Min(_at + 1, text.Length);

            while (_at < text.Length && char.IsAsciiLetter(text[_at]))
            {
                _at++;
            }

            Written.Append(text, from, _at - from);
        }

        /// <summary>Whether a slash at this place begins a pattern: after a sign that a value cannot end with, or after a word of the language that one follows.</summary>
        private bool PatternMayBegin()
        {
            var end = Written.Length - 1;

            while (end >= 0 && char.IsWhiteSpace(Written[end]))
            {
                end--;
            }

            if (end < 0 || BeforeAPattern.Contains(Written[end], StringComparison.Ordinal))
            {
                return true;
            }

            var start = end;

            while (start >= 0 && (char.IsAsciiLetterOrDigit(Written[start]) || Written[start] is '_' or '$'))
            {
                start--;
            }

            return start < end && WordsBeforeAPattern.Contains(Written.ToString(start + 1, end - start));
        }

        // What a backslash stands for with the sign after it: a blank for what ends a line or
        // sets a tab, and otherwise the sign itself.
        private static char Escaped(char sign) => sign is 'n' or 'r' or 't' ? ' ' : sign;
    }
}
