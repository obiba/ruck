// Runs rust/rserve/tests/exprs.txt through Rock's REngine/Rserve 0.6-8.1 Java client and prints a
// canonical dump, the ground truth for the Rust `rserve` crate (rust/rserve/tests/java.txt).
// java -cp '.:REngine-0.6-8.1.jar:Rserve-0.6-8.1.jar' Probe <port> <exprs.txt>
import java.nio.file.*;
import java.util.*;
import org.rosuda.REngine.*;
import org.rosuda.REngine.Rserve.*;

public class Probe {
  static String str(String s) {
    if (s == null) return "NA";
    StringBuilder b = new StringBuilder("\"");
    for (char c : s.toCharArray()) {
      if (c == '"' || c == '\\') b.append('\\').append(c);
      else if (c < 0x20 || c > 0x7e) b.append(String.format("\\u%04x", (int) c));
      else b.append(c);
    }
    return b.append('"').toString();
  }

  static String dump(REXP r) throws Exception {
    StringBuilder b = new StringBuilder();
    if (r == null) return "null";
    if (r instanceof REXPNull) b.append("NULL");
    else if (r instanceof REXPInteger) { b.append("INT["); int[] v = r.asIntegers(); for (int i = 0; i < v.length; i++) b.append(i > 0 ? "," : "").append(REXPInteger.isNA(v[i]) ? "NA" : String.valueOf(v[i])); b.append("]"); }
    else if (r instanceof REXPDouble) { b.append("DBL["); double[] v = r.asDoubles(); for (int i = 0; i < v.length; i++) b.append(i > 0 ? "," : "").append(Long.toHexString(Double.doubleToRawLongBits(v[i]))); b.append("]"); }
    else if (r instanceof REXPString) { b.append("STR["); String[] v = r.asStrings(); if (v.length > 5) b.append(v.length).append(":").append(v[0].length()).append(":").append(str(v[0].substring(0, Math.min(8, v[0].length())))); else for (int i = 0; i < v.length; i++) b.append(i > 0 ? "," : "").append(str(v[i])); b.append("]"); if (v.length == 1 && v[0] != null && v[0].length() > 100) { b.setLength(0); b.append("STR[len=").append(v[0].length()).append(",").append(str(v[0].substring(0, 8))).append("]"); } }
    else if (r instanceof REXPLogical) { b.append("LGL["); REXPLogical l = (REXPLogical) r; boolean[] na = l.isNA(); boolean[] t = l.isTRUE(); for (int i = 0; i < na.length; i++) b.append(i > 0 ? "," : "").append(na[i] ? "NA" : t[i] ? "T" : "F"); b.append("]"); }
    else if (r instanceof REXPRaw) { byte[] v = r.asBytes(); b.append("RAW[").append(v.length).append(":"); long h = 1125899906842597L; for (byte x : v) h = 31 * h + x; if (v.length <= 16) { for (byte x : v) b.append(String.format("%02x", x)); } else b.append(Long.toHexString(h)); b.append("]"); }
    else if (r instanceof REXPGenericVector) { b.append("VEC("); RList l = r.asList(); for (int i = 0; i < l.size(); i++) b.append(i > 0 ? "," : "").append(l.isNamed() && l.keyAt(i) != null ? l.keyAt(i) + "=" : "").append(dump(l.at(i))); b.append(")"); }
    else if (r instanceof REXPList) { b.append("LIST("); RList l = r.asList(); for (int i = 0; i < l.size(); i++) b.append(i > 0 ? "," : "").append(l.isNamed() && l.keyAt(i) != null ? l.keyAt(i) + "=" : "").append(dump(l.at(i))); b.append(")"); }
    else if (r instanceof REXPSymbol) b.append("SYM[").append(str(r.asString())).append("]");
    else b.append("OTHER");
    REXPList a = r._attr();
    if (a != null) {
      RList l = a.asList();
      b.append("{");
      for (int i = 0; i < l.size(); i++) b.append(i > 0 ? "," : "").append(l.keyAt(i)).append("=").append(dump(l.at(i)));
      b.append("}");
    }
    return b.toString();
  }

  static String line(RConnection c, String expr) {
    try {
      REXP r = c.eval(expr);
      return "OK " + dump(r) + (r != null && r.inherits("try-error") ? " try-error" : "");
    } catch (RserveException e) {
      return "ERR " + e.getMessage();
    } catch (Exception e) {
      return "EXC " + e.getClass().getSimpleName() + ": " + e.getMessage();
    }
  }

  public static void main(String[] args) throws Exception {
    int port = Integer.parseInt(args[0]);
    RConnection c = new RConnection("127.0.0.1", port);
    System.out.println("needLogin " + c.needLogin());
    c.setStringEncoding("utf8");
    for (String expr : Files.readAllLines(Paths.get(args[1]))) System.out.println(expr + " => " + line(c, expr));
    // assign
    c.assign("s1", "é 'quoted' \"x\"");
    System.out.println("assign string => " + line(c, "s1"));
    c.assign("r1", new REXPRaw(new byte[]{0, 1, 2, (byte) 255, 5}));
    System.out.println("assign raw => " + line(c, "r1"));
    byte[] big = new byte[20000001]; for (int i = 0; i < big.length; i++) big[i] = (byte) (i * 7);
    c.assign("r2", new REXPRaw(big));
    System.out.println("assign big raw => " + line(c, "c(length(r2), as.integer(r2[c(1, 2, 20000001)]))"));
    try { c.setStringEncoding("klingon"); System.out.println("setEncoding bad => OK"); } catch (RserveException e) { System.out.println("setEncoding bad => ERR " + e.getMessage()); }
    try { c.assign("1 bad", "v"); System.out.println("assign bad symbol => " + line(c, "get('1 bad')")); } catch (RserveException e) { System.out.println("assign bad symbol => ERR " + e.getMessage()); }
    // files
    RFileOutputStream os = c.createFile("probe.bin");
    byte[] data = new byte[200000]; for (int i = 0; i < data.length; i++) data[i] = (byte) (i % 251);
    os.write(data); os.close();
    System.out.println("write file => " + line(c, "c(file.size('probe.bin'), sum(as.integer(readBin('probe.bin', 'raw', 300000))))"));
    RFileInputStream is = c.openFile("probe.bin");
    java.io.ByteArrayOutputStream bo = new java.io.ByteArrayOutputStream();
    byte[] buf = new byte[81920]; int n; while ((n = is.read(buf)) > 0) bo.write(buf, 0, n); is.close();
    System.out.println("read file => " + dump(new REXPRaw(bo.toByteArray())));
    c.createFile("empty.bin").close();
    RFileInputStream es = c.openFile("empty.bin"); System.out.println("read empty => " + es.read(buf)); es.close();
    try { c.openFile("missing.bin"); System.out.println("open missing => OK"); } catch (java.io.IOException e) { System.out.println("open missing => IOException " + e.getMessage()); }
    c.close();
  }
}
