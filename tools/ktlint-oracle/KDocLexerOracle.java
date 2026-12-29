import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import org.jetbrains.kotlin.kdoc.lexer.KDocLexer;

/**
 * Tokens of the KDoc lexer embedded in a ktlint jar: one line of `KIND:utf16Length` per KDoc of a NUL-separated file.
 * java -cp &lt;ktlint-1.8.0 jar&gt; tools/ktlint-oracle/KDocLexerOracle.java in.kdocs &gt; out.tokens
 */
public class KDocLexerOracle {
    public static void main(String[] args) throws Exception {
        String input = Files.readString(Path.of(args[0]), StandardCharsets.UTF_8);
        StringBuilder out = new StringBuilder();
        for (String kdoc : input.split("\0")) {
            KDocLexer lexer = new KDocLexer();
            lexer.start(kdoc);
            String separator = "";
            while (lexer.getTokenType() != null) {
                int length = lexer.getTokenEnd() - lexer.getTokenStart();
                out.append(separator).append(lexer.getTokenType()).append(':').append(length);
                separator = " ";
                lexer.advance();
            }
            out.append('\n');
        }
        System.out.print(out);
    }
}
