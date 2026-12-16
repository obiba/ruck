import org.springframework.security.crypto.bcrypt.BCryptPasswordEncoder;
import org.springframework.security.crypto.password.Pbkdf2PasswordEncoder;
import org.springframework.security.crypto.scrypt.SCryptPasswordEncoder;
public class Vec {
  public static void main(String[] a) {
    String[] pws = {"password", "péss wörd 😀", ""};
    var s = SCryptPasswordEncoder.defaultsForSpringSecurity_v5_8();
    var p = Pbkdf2PasswordEncoder.defaultsForSpringSecurity_v5_8();
    var b = new BCryptPasswordEncoder();
    for (String pw : new String[]{"password", "péss wörd 😀"}) {
      System.out.println("scrypt\t" + pw + "\t" + s.encode(pw));
      System.out.println("pbkdf2\t" + pw + "\t" + p.encode(pw));
      System.out.println("bcrypt\t" + pw + "\t" + b.encode(pw));
    }
    String longpw = "x".repeat(72); String h = b.encode(longpw); System.out.println("bcrypt-check80\t" + b.matches("x".repeat(80), h));
    System.out.println("bcrypt\t" + "x".repeat(80) + "\t" + h);
  }
}
